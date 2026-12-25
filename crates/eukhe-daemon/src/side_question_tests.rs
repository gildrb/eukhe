use super::*;
use crate::durable_test_support::{answer, ask, hosted, kinds, Fixture};
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_text, faux_tool_call, FauxAssistantMessageOptions, FauxResponseStep,
};
use tokio::sync::broadcast::Receiver;

/// A reply that parks until the request's abort lands, then (once
/// `gate` opens, when given) answers; the faux stream then ends
/// aborted. The returned notify fires once the request reached the
/// model, so a test aborts a run that is in flight, never one still
/// starting. The settle happens by synchronization, never by a timing
/// budget.
fn parking_reply(
  gate: Option<Arc<tokio::sync::Notify>>,
) -> (FauxResponseStep, Arc<tokio::sync::Notify>) {
  let started = Arc::new(tokio::sync::Notify::new());
  let reached = Arc::clone(&started);
  let step = FauxResponseStep::Factory(Arc::new(move |_context, options, _state, _model| {
    reached.notify_one();
    let signal = options.and_then(|options| options.stream.request.signal.clone());
    let gate = gate.clone();
    Box::pin(async move {
      if let Some(signal) = signal {
        signal.cancelled().await;
      }
      if let Some(gate) = gate {
        gate.notified().await;
      }
      Ok(faux_assistant_message(
        "partial",
        FauxAssistantMessageOptions::default(),
      ))
    })
  }));
  (step, started)
}

/// Start `id` for `client` on a parked reply and wait until it is in
/// flight.
async fn start_parked(
  harness: &Harness,
  id: &str,
  client: &str,
  gate: Option<Arc<tokio::sync::Notify>>,
) {
  let (reply, started) = parking_reply(gate);
  harness.fixture.faux.append_responses(vec![reply]);
  let response = harness.manager.start(&start_payload(id, client));
  assert!(response.success, "{response:?}");
  started.notified().await;
}

struct Harness {
  fixture: Fixture,
  slot: SessionSlot,
  pump: Arc<EventPump>,
  manager: SideQuestionManager,
}

impl Harness {
  async fn new() -> Self {
    let fixture = Fixture::new();
    let slot = SessionSlot::default();
    slot.replace(hosted(&fixture).await);
    let pump = Arc::new(EventPump::new());
    let manager = SideQuestionManager::new(slot.clone(), Arc::clone(&pump), "sess-1".to_string());
    Harness {
      fixture,
      slot,
      pump,
      manager,
    }
  }

  async fn close(self) {
    if let Some(session) = self.slot.take() {
      session.close(cx()).await.expect("close");
    }
  }
}

fn start_payload(id: &str, client: &str) -> Value {
  json!({ "sideQuestionId": id, "clientId": client, "question": "what?" })
}

fn drain(receiver: &mut Receiver<Arc<OutboundFrame>>) -> Vec<Value> {
  let mut events = Vec::new();
  while let Ok(frame) = receiver.try_recv() {
    assert_eq!(
      frame.outbound_type,
      crate::worker::OutboundType::SideQuestionEvent
    );
    let payload: Value = serde_json::from_slice(&frame.payload).unwrap();
    events.push(payload["event"].clone());
  }
  events
}

fn statuses(events: &[Value]) -> Vec<String> {
  events
    .iter()
    .map(|event| event["status"].as_str().expect("status").to_string())
    .collect()
}

/// Wait for the terminal frame of `id` (the registry drained).
async fn settled(manager: &SideQuestionManager) {
  let deadline = std::time::Instant::now() + Duration::from_secs(5);
  while !manager.runs.lock().unwrap().is_empty() {
    assert!(
      std::time::Instant::now() < deadline,
      "the run never settled out of the registry"
    );
    tokio::time::sleep(Duration::from_millis(5)).await;
  }
}

/// A side question answers from the main conversation's context with
/// running frames then the complete answer, and leaves the session's
/// history untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_question_answers_without_touching_the_session() {
  let harness = Harness::new().await;
  let main = harness.slot.get().unwrap().main().unwrap();
  ask(&harness.fixture, &main, "hello", "hi").await;
  let before = kinds(&main).await;
  let mut receiver = harness.pump.subscribe();
  harness
    .fixture
    .faux
    .append_responses(vec![answer("forty-two")]);

  let response = harness.manager.start(&start_payload("sq-1", "client-1"));
  assert!(response.success, "{response:?}");
  settled(&harness.manager).await;

  let events = drain(&mut receiver);
  let statuses = statuses(&events);
  assert_eq!(statuses.first().map(String::as_str), Some("running"));
  assert_eq!(statuses.last().map(String::as_str), Some("complete"));
  assert_eq!(
    events.last().unwrap(),
    &json!({ "id": "sq-1", "question": "what?", "answer": "forty-two", "status": "complete" })
  );
  assert_eq!(kinds(&main).await, before, "nothing entered the session");
  harness.close().await;
}

/// The handler guards answer the TS error strings.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn start_guards_answer_the_ts_errors() {
  let detached = SideQuestionManager::new(
    SessionSlot::default(),
    Arc::new(EventPump::new()),
    "s".into(),
  );
  let missing = detached.start(&json!({ "question": "q" }));
  assert_eq!(
    missing.error.as_deref(),
    Some("Side question id is required")
  );
  let empty = detached.start(&json!({ "sideQuestionId": "a" }));
  assert_eq!(empty.error.as_deref(), Some("Question cannot be empty"));

  let harness = Harness::new().await;
  start_parked(&harness, "sq-1", "client-1", None).await;
  let duplicate = harness.manager.start(&start_payload("sq-1", "client-2"));
  assert_eq!(
    duplicate.error.as_deref(),
    Some("Side question already exists: sq-1")
  );
  let same_client = harness.manager.start(&start_payload("sq-2", "client-1"));
  assert_eq!(
    same_client.error.as_deref(),
    Some("A side question is already running for this client and session")
  );
  let foreign = harness
    .manager
    .abort(&json!({ "sideQuestionId": "sq-1", "clientId": "client-2" }));
  assert_eq!(foreign.data, Some(json!({ "aborted": false })));
  let owner = harness
    .manager
    .abort(&json!({ "sideQuestionId": "sq-1", "clientId": "client-1" }));
  assert_eq!(owner.data, Some(json!({ "aborted": true })));
  settled(&harness.manager).await;
  harness.close().await;
}

/// The close paths (`shutdown`, `kill`) abort every live run and wait
/// for the cancelled events to queue before the process exits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_settle_queues_the_cancelled_events() {
  let harness = Harness::new().await;
  let mut receiver = harness.pump.subscribe();
  start_parked(&harness, "sq-1", "client-1", None).await;

  harness
    .manager
    .abort_all_and_settle(Duration::from_secs(5))
    .await;

  assert_eq!(
    statuses(&drain(&mut receiver)),
    ["running", "cancelled"],
    "the initial running event and the terminal cancelled event both queued"
  );
  assert!(harness.manager.runs.lock().unwrap().is_empty());
  harness.close().await;
}

/// A close owns the registry's tail: once the aborts began, a racing
/// start is rejected instead of being admitted into a worker about to
/// exit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn start_during_the_close_is_rejected() {
  let harness = Harness::new().await;
  start_parked(&harness, "sq-1", "client-1", None).await;
  harness
    .manager
    .abort_all_and_settle(Duration::from_secs(5))
    .await;

  let late = harness.manager.start(&start_payload("sq-2", "client-1"));
  assert_eq!(
    late.error.as_deref(),
    Some("Active session sess-1 is closing")
  );
  harness.close().await;
}

/// The detach abort keeps the registry entry until the run's terminal
/// cancelled event queued.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn detach_abort_settles_the_entry_it_aborts() {
  let harness = Harness::new().await;
  let mut receiver = harness.pump.subscribe();
  start_parked(&harness, "sq-1", "client-1", None).await;

  harness.manager.abort_for_client("client-1");
  settled(&harness.manager).await;

  assert_eq!(statuses(&drain(&mut receiver)), ["running", "cancelled"]);
  harness.close().await;
}

/// A same-id restart that reacts to the cancelled event never reads a
/// stale registry entry: the terminal path frees the id and queues the
/// cancelled frame under one registry hold. The probe takes the hold,
/// opens the reply gate under it, and no cancelled frame may queue
/// while it is taken.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn same_id_restart_after_the_cancelled_event_is_admitted() {
  let harness = Harness::new().await;
  let gate = Arc::new(tokio::sync::Notify::new());
  let mut receiver = harness.pump.subscribe();
  start_parked(&harness, "sq-1", "client-1", Some(Arc::clone(&gate))).await;
  harness.manager.abort_for_client("client-1");

  {
    let runs = harness.manager.runs.lock().unwrap();
    assert!(
      runs.contains_key("sq-1"),
      "the aborted run is still registered"
    );
    gate.notify_one();
    let deadline = std::time::Instant::now() + Duration::from_millis(300);
    while std::time::Instant::now() < deadline {
      assert!(
        !statuses(&drain(&mut receiver))
          .iter()
          .any(|status| status == "cancelled"),
        "the cancelled frame queued while the registry hold was taken"
      );
      std::thread::sleep(Duration::from_millis(1));
    }
    drop(runs);
  }
  settled(&harness.manager).await;
  assert_eq!(statuses(&drain(&mut receiver)), ["cancelled"]);

  harness.fixture.faux.append_responses(vec![answer("again")]);
  let restart = harness.manager.start(&start_payload("sq-1", "client-1"));
  assert!(restart.success, "same-id restart after cancel: {restart:?}");
  settled(&harness.manager).await;
  harness.close().await;
}

/// The tool declarations ride along, but a call is deactivated: the
/// block error answers it and the follow-up turn answers from
/// context.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tool_calls_answer_the_block_error_and_the_next_turn_answers() {
  let harness = Harness::new().await;
  let mut receiver = harness.pump.subscribe();
  let call = faux_assistant_message(
    vec![faux_tool_call(
      "python",
      serde_json::Map::new(),
      Some("call-1".to_string()),
    )],
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::ToolUse),
      ..FauxAssistantMessageOptions::default()
    },
  );
  let follow_up = FauxResponseStep::factory(|context, _, _, _| {
    // The blocked call reached the model as the deactivated-tool
    // answer.
    let blocked = context.messages().iter().any(|message| {
      matches!(message, Message::ToolResult(result) if result.is_error
                    && result.tool_call_id == "call-1"
                    && result.content.first().is_some_and(|block|
                        matches!(block, UserContentBlock::Text(text)
                            if text.text.as_ref() == SIDE_QUESTION_TOOL_BLOCKED)))
    });
    assert!(blocked, "the block error must answer the call");
    Ok(faux_assistant_message(
      "answered from context",
      FauxAssistantMessageOptions::default(),
    ))
  });
  harness
    .fixture
    .faux
    .append_responses(vec![call.into(), follow_up]);

  let response = harness.manager.start(&start_payload("sq-1", "client-1"));
  assert!(response.success, "{response:?}");
  settled(&harness.manager).await;

  let events = drain(&mut receiver);
  assert_eq!(
    events.last().unwrap(),
    &json!({
        "id": "sq-1", "question": "what?",
        "answer": "answered from context", "status": "complete",
    })
  );
  harness.close().await;
}

/// A model that keeps calling deactivated tools hits the turn cap
/// (three tool turns); the answer is the last text its turns
/// produced.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_calling_model_hits_the_turn_cap() {
  let harness = Harness::new().await;
  let mut receiver = harness.pump.subscribe();
  let turn = |text: &str| {
    faux_assistant_message(
      vec![
        faux_text(text),
        faux_tool_call("python", serde_json::Map::new(), Some(text.to_string())),
      ],
      FauxAssistantMessageOptions {
        stop_reason: Some(StopReason::ToolUse),
        ..FauxAssistantMessageOptions::default()
      },
    )
  };
  harness.fixture.faux.append_responses(vec![
    turn("first").into(),
    turn("second").into(),
    turn("third").into(),
  ]);

  let response = harness.manager.start(&start_payload("sq-1", "client-1"));
  assert!(response.success, "{response:?}");
  settled(&harness.manager).await;

  let events = drain(&mut receiver);
  assert_eq!(
    events.last().unwrap(),
    &json!({
        "id": "sq-1", "question": "what?",
        "answer": "third", "status": "complete",
    }),
    "the capped run answers the last non-empty turn text"
  );
  // Exactly the three capped turns ran.
  assert_eq!(harness.fixture.faux.state().call_count, 3);
  harness.close().await;
}

/// A retryable provider failure retries with the session's policy:
/// the failed assistant turn drops and the re-run answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retryable_failure_drops_the_failed_turn_and_retries() {
  let harness = Harness::new().await;
  // A 1ms backoff keeps the retry deterministic-fast.
  harness
    .fixture
    .settings(&json!({ "retry": { "enabled": true, "baseDelayMs": 1, "maxRetries": 3 } }));
  let mut receiver = harness.pump.subscribe();
  let failure = faux_assistant_message(
    "",
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::Error),
      error_message: Some("overloaded".to_string()),
      ..FauxAssistantMessageOptions::default()
    },
  );
  let retry = FauxResponseStep::factory(|context, _, _, _| {
    // The failed assistant turn did not survive into the retry.
    assert!(
      !context.messages().iter().any(|message| matches!(message,
                    Message::Assistant(assistant) if assistant.stop_reason == StopReason::Error)),
      "the failed turn must drop before the retry"
    );
    Ok(faux_assistant_message(
      "recovered",
      FauxAssistantMessageOptions::default(),
    ))
  });
  harness
    .fixture
    .faux
    .append_responses(vec![failure.into(), retry]);

  let response = harness.manager.start(&start_payload("sq-1", "client-1"));
  assert!(response.success, "{response:?}");
  settled(&harness.manager).await;

  let events = drain(&mut receiver);
  assert_eq!(
    events.last().unwrap(),
    &json!({
        "id": "sq-1", "question": "what?",
        "answer": "recovered", "status": "complete",
    })
  );
  assert_eq!(harness.fixture.faux.state().call_count, 2);
  harness.close().await;
}
