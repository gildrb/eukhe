use super::*;
use crate::durable_test_support::{loop_sends, Fixture, SESSION_ID};
use crate::rpc::session::{ConnectionOutputs, RpcEngineError, RpcEngineHandle};
use eukhe_ai::providers::faux::FauxResponseStep;
use eukhe_durable::types::SubmissionId;
use eukhe_types::loop_mode::LoopStatus;
use eukhe_types::pi_ai::UserContent;
use futures::FutureExt;

/// The RPC state over one fixture session, and the frames it writes.
async fn rpc_state(
  fixture: &Fixture,
) -> (Arc<RpcState>, tokio::sync::mpsc::UnboundedReceiver<Value>) {
  let opened = std::sync::Mutex::new(Some(RpcEngineHandle {
    session: Arc::new(fixture.open(SESSION_ID).await),
    session_lease: None,
  }));
  let factory: crate::rpc::session::RpcEngineFactory = Arc::new(move |_request| {
    let handle = opened
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .take();
    Box::pin(
      async move { handle.ok_or_else(|| RpcEngineError::new("the fixture opens one session")) },
    )
  });
  let (writer, frames) = LineWriter::channel();
  let session = RpcSession::start(factory, ConnectionOutputs::new(writer.clone()))
    .await
    .expect("the rpc session starts");
  let state = Arc::new(RpcState {
    session: Arc::new(session),
    writer,
    model_ops: tokio::sync::Mutex::new(()),
    session_ops: tokio::sync::Mutex::new(()),
  });
  (state, frames)
}

#[tokio::test]
async fn session_replacement_waits_for_prior_input_but_reads_stay_live() {
  let fixture = Fixture::new();
  let (state, mut frames) = rpc_state(&fixture).await;
  let mut dispatch = crate::rpc::Dispatch::default();
  let gate = state.session_ops.lock().await;
  for (name, payload) in [
    ("prompt", json!({"message": "/loop 3"})),
    ("new_session", json!({})),
    ("get_state", json!({})),
  ] {
    dispatch.submit(
      Arc::clone(&state),
      protocol::RpcCommand {
        id: Some(json!(name)),
        command: name.to_owned(),
        payload,
      },
    );
  }
  // The fixture only opens once, so the replacement will report a failure.
  // Even that response must follow the prompt it would have displaced.
  let mut gate = Some(gate);
  for expected in ["get_state", "prompt", "new_session"] {
    loop {
      let frame = tokio::time::timeout(std::time::Duration::from_secs(5), frames.recv())
        .await
        .expect("RPC response deadline")
        .expect("writer stays open");
      if frame.get("id").is_some() {
        assert_eq!(frame["id"], expected);
        assert_eq!(frame["success"], expected != "new_session");
        break;
      }
    }
    gate.take();
  }
  state.session.dispose().await;
}

/// The `loop` field of `get_state`.
async fn state_loop(state: &Arc<RpcState>) -> Value {
  match get_state(state).await.expect("get_state") {
    ResponseData::Present(data) => data["loop"].clone(),
    ResponseData::Absent => panic!("get_state answers data"),
  }
}

/// The next `loop_update` frame the connection writes.
async fn next_loop_update(frames: &mut tokio::sync::mpsc::UnboundedReceiver<Value>) -> Value {
  loop {
    let frame = frames.recv().await.expect("the writer stays open");
    if frame["type"] == "loop_update" {
      return frame;
    }
  }
}

/// `get_state` carries the loop (off on a fresh session), and the
/// connection publishes a `loop_update` only when the loop changed:
/// the watch's first value (the off loop the connection started
/// with) publishes nothing, so the first frame is the armed loop,
/// and the stop is the second.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn get_state_and_loop_update_carry_the_loop() {
  let fixture = Fixture::new();
  let (state, mut frames) = rpc_state(&fixture).await;
  assert_eq!(state_loop(&state).await, json!(LoopStatus::default()));

  prompt_commands::prompt(&state, &json!({ "message": "/loop 3" }))
    .await
    .expect("/loop 3");
  let armed = next_loop_update(&mut frames).await;
  assert_eq!(
    armed,
    json!({ "type": "loop_update", "loop": state_loop(&state).await })
  );
  assert_eq!(armed["loop"]["phase"], json!({ "state": "armed" }));

  prompt_commands::prompt(&state, &json!({ "message": "/loop --stop" }))
    .await
    .expect("/loop --stop");
  let stopped = next_loop_update(&mut frames).await;
  assert_eq!(
    stopped,
    json!({ "type": "loop_update", "loop": state_loop(&state).await })
  );
  assert_eq!(
    stopped["loop"]["phase"],
    json!({ "state": "ended", "end": "stopped" })
  );
  state.session.dispose().await;
}

const DEADLINE: std::time::Duration = std::time::Duration::from_secs(20);

/// A model request that never answers: `reached` turns true once it
/// is asked, and only a cancel ends it.
fn stuck() -> (FauxResponseStep, tokio::sync::watch::Receiver<bool>) {
  let (reached, reached_rx) = tokio::sync::watch::channel(false);
  let step = FauxResponseStep::Factory(Arc::new(move |_, options, _, _| {
    reached.send_replace(true);
    let signal = options.and_then(|options| options.stream.request.signal.clone());
    async move {
      if let Some(signal) = signal {
        Err(signal.cancelled().await)
      } else {
        futures::future::pending().await
      }
    }
    .boxed()
  }));
  (step, reached_rx)
}

/// A `compact` that cuts a loop's turn holds the loop across the
/// compaction: the loop is not paused, and the cut turn is sent again
/// as the same iteration. The user's `abort` of that turn pauses it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compact_sends_a_cut_loop_turn_again_and_abort_pauses_the_loop() {
  let fixture = Fixture::new();
  let (cut, mut cut_reached) = stuck();
  let (resent, mut resent_reached) = stuck();
  fixture.faux.append_responses(vec![cut, resent]);
  let (state, mut frames) = rpc_state(&fixture).await;
  let main = state.session.session().await.main();

  prompt_commands::prompt(&state, &json!({ "message": "/loop 3 go" }))
    .await
    .expect("/loop 3 go");
  cut_reached
    .wait_for(|reached| *reached)
    .await
    .expect("the loop's turn runs");
  // Nothing before the cut turn to summarize: the compaction skips,
  // and the held loop takes its turn up again all the same.
  let compacted = compact(&state, &json!({})).await;
  assert!(
    matches!(
      compacted,
      Err(RpcCommandError::Compaction(ManualCompactionError::Skipped(
        _
      )))
    ),
    "{compacted:?}"
  );
  // A paused loop never sends it: bound the wait.
  tokio::time::timeout(DEADLINE, resent_reached.wait_for(|reached| *reached))
    .await
    .expect("the held loop never sent the cut turn again")
    .expect("the cut turn is sent again");
  let held = state_loop(&state).await;
  assert_eq!(
    (&held["phase"], &held["iteration"]),
    (&json!({ "state": "turn" }), &json!(1))
  );
  let resent = vec![("go".to_owned(), Some(1)), ("go".to_owned(), Some(1))];
  assert_eq!(loop_sends(&main).await, resent);
  while let Ok(frame) = frames.try_recv() {
    assert_ne!(
      frame["loop"]["phase"],
      json!({ "state": "paused" }),
      "the compaction paused the loop: {frame}"
    );
  }

  state.session.abort().await.expect("abort");
  let paused = json!({ "state": "paused" });
  tokio::time::timeout(DEADLINE, async {
    while next_loop_update(&mut frames).await["loop"]["phase"] != paused {}
  })
  .await
  .expect("the abort never paused the loop");
  assert_eq!(state_loop(&state).await["phase"], paused);
  assert_eq!(loop_sends(&main).await, resent);
  state.session.dispose().await;
}

/// The answer `handle_command` writes for `command` with `payload`.
async fn answer(state: &Arc<RpcState>, command: &str, payload: Value) -> Value {
  handle_command(
    state,
    protocol::RpcCommand {
      id: None,
      command: command.to_owned(),
      payload,
    },
  )
  .await
}

/// Headless RPC serves `undo_turn` and `get_turn_diff`: while a run is
/// going the undo is refused (the daemon wire's and the SDK's refusal)
/// and the diff answers; once the run ends the undo restores the
/// turn's start, and the next one has nothing left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn undo_turn_is_refused_during_the_run_and_get_turn_diff_answers() {
  let fixture = Fixture::new();
  let (running, mut reached) = stuck();
  fixture.faux.append_responses(vec![running]);
  let (state, _frames) = rpc_state(&fixture).await;

  prompt_commands::prompt(&state, &json!({ "message": "go" }))
    .await
    .expect("prompt");
  reached
    .wait_for(|reached| *reached)
    .await
    .expect("the turn runs");
  let refused = answer(&state, "undo_turn", json!({})).await;
  let diff = answer(&state, "get_turn_diff", json!({ "scope": "all" })).await;
  let bad_scope = answer(&state, "get_turn_diff", json!({ "scope": "week" })).await;

  state.session.abort().await.expect("abort");
  let session = state.session.session().await;
  tokio::time::timeout(DEADLINE, session.main().wait_for_idle(&rpc_context()))
    .await
    .expect("the run ends")
    .expect("idle");
  let undone = answer(&state, "undo_turn", json!({})).await;
  let none_left = answer(&state, "undo_turn", json!({})).await;
  assert_eq!(
    (refused, diff, bad_scope, undone, none_left),
    (
      json!({ "type": "response", "command": "undo_turn", "success": false,
                    "error": "A run is going: /undo is refused until it ends" }),
      json!({ "type": "response", "command": "get_turn_diff", "success": true,
                    "data": { "diff": "", "paths": [], "skipped": [] } }),
      json!({ "type": "response", "command": "get_turn_diff", "success": false,
                    "error": "get_turn_diff requires scope" }),
      json!({ "type": "response", "command": "undo_turn", "success": true,
                    "data": { "restored": [], "turn": 1, "left": 0, "notUndone": [] } }),
      json!({ "type": "response", "command": "undo_turn", "success": false,
                    "error": "Nothing to undo" }),
    )
  );
  state.session.dispose().await;
}

#[test]
fn session_actions_preview_queued_inputs_only() {
  let items = vec![
    InboxItem::Steer {
      id: SubmissionId::from_number(1),
      content: UserContent::Text("steer this".into()),
      entry: None,
      origin: eukhe_types::input_origin::InputOrigin::User,
    },
    InboxItem::Write {
      id: SubmissionId::from_number(2),
      entry: eukhe_chord::json::JsonValue::Null,
    },
    InboxItem::FollowUp {
      id: SubmissionId::from_number(3),
      content: UserContent::Text("fu this".into()),
      entry: None,
      origin: eukhe_types::input_origin::InputOrigin::User,
    },
  ];
  assert_eq!(
    session_actions_snapshot(&items, true),
    json!({
        "queuedCount": 2,
        "steering": ["steer this"],
        "followUps": ["fu this"],
        "active": { "kind": "turn", "phase": "running" },
    })
  );
  assert_eq!(
    session_actions_snapshot(&[], false),
    json!({ "queuedCount": 0, "steering": [], "followUps": [] })
  );
}
