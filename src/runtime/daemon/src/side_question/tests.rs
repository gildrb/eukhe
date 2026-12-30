use super::*;
use crate::durable_test_support::{answer, ask, hosted, kinds, Fixture};
use eukhe_ai::providers::faux::{
  faux_assistant_message, faux_text, faux_thinking, faux_tool_call, FauxAssistantMessageOptions,
  FauxResponseStep,
};
use eukhe_ai::utils::event_stream::AssistantMessageEventStream;
use eukhe_ai::utils::transcript::{get_current_system_prompt, get_declared_tools};
use eukhe_durable::harness::types::{ContextOptions, InputSubmissionDraft};
use eukhe_types::pi_ai::Tool;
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
  while !lock_registry(&manager.registry).runs.is_empty() {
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
async fn a_side_question_answers_without_touching_the_session() -> anyhow::Result<()> {
  let harness = Harness::new().await;
  let hosted = harness
    .slot
    .get()
    .ok_or_else(|| anyhow::anyhow!("session"))?;
  let main = hosted.main()?;
  ask(&harness.fixture, &main, "hello", "hi").await;
  let before = kinds(&main).await;
  let mut receiver = harness.pump.subscribe();
  let history = main
    .context(cx(), ContextOptions::default())
    .await?
    .messages;
  assert_ne!(get_declared_tools(&history), Vec::<Tool>::new());
  let prompt = get_current_system_prompt(&history);
  let mut provider = harness.fixture.faux.provider.clone();
  provider.stream_simple = Arc::new(move |_, context, _| {
    let messages = context.messages();
    assert_eq!(get_declared_tools(messages), Vec::<Tool>::new());
    assert_eq!(get_current_system_prompt(messages), prompt);
    assert!(messages.iter().any(|message| matches!(message,
      Message::Assistant(reply) if reply.content.content_text("") == "hi"
    )));
    let stream = AssistantMessageEventStream::new();
    stream.end(Some(faux_assistant_message(
      vec![faux_thinking("private"), faux_text("forty-two")],
      FauxAssistantMessageOptions::default(),
    )));
    stream
  });
  hosted.deps().models.set_provider(provider);

  let response = harness.manager.start(&start_payload("sq-1", "client-1"));
  assert!(response.success, "{response:?}");
  settled(&harness.manager).await;

  let events = drain(&mut receiver);
  let statuses = statuses(&events);
  assert_eq!(statuses, ["running", "running", "complete"]);
  assert_eq!(events[1]["answer"], "forty-two");
  assert_eq!(
    events.last().unwrap(),
    &json!({ "id": "sq-1", "question": "what?", "answer": "forty-two", "status": "complete" })
  );
  assert_eq!(kinds(&main).await, before, "nothing entered the session");
  harness.close().await;
  Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn side_answer_and_cancel_leave_a_live_main_request_running() -> anyhow::Result<()> {
  let harness = Harness::new().await;
  let hosted = harness
    .slot
    .get()
    .ok_or_else(|| anyhow::anyhow!("session"))?;
  let main = hosted.main()?;
  let started = Arc::new(tokio::sync::Notify::new());
  let reached = Arc::clone(&started);
  let release = Arc::new(tokio::sync::Notify::new());
  let gate = Arc::clone(&release);
  let reply = FauxResponseStep::Factory(Arc::new(move |_, _, _, _| {
    let gate = Arc::clone(&gate);
    reached.notify_one();
    Box::pin(async move {
      gate.notified().await;
      Ok(faux_assistant_message(
        "main answer",
        FauxAssistantMessageOptions::default(),
      ))
    })
  }));
  harness
    .fixture
    .faux
    .append_responses(vec![reply, answer("side answer")]);
  let submission = main
    .submit(InputSubmissionDraft::new("main question"), cx())
    .await?;
  tokio::time::timeout(Duration::from_secs(5), started.notified()).await?;
  let mut receiver = harness.pump.subscribe();
  let response = harness.manager.start(&start_payload("sq-1", "client-1"));
  assert!(response.success, "{response:?}");
  settled(&harness.manager).await;
  let events = drain(&mut receiver);
  assert!(events
    .iter()
    .any(|event| event["status"] == "running" && event["answer"] == "side answer"));
  assert_eq!(
    events
      .last()
      .map(|event| (&event["status"], &event["answer"])),
    Some((&json!("complete"), &json!("side answer")))
  );

  start_parked(&harness, "sq-2", "client-1", None).await;
  harness.manager.abort_for_client("client-1");
  settled(&harness.manager).await;
  assert_eq!(statuses(&drain(&mut receiver)), ["running", "cancelled"]);
  release.notify_one();
  tokio::time::timeout(Duration::from_secs(5), submission.wait(cx())).await??;
  let history = main
    .context(cx(), ContextOptions::default())
    .await?
    .messages;
  assert_ne!(get_declared_tools(&history), Vec::<Tool>::new());
  let answers: Vec<_> = history
    .iter()
    .filter_map(|message| message.as_assistant())
    .map(|reply| reply.content.content_text(""))
    .collect();
  assert_eq!(answers, ["main answer"]);
  harness.close().await;
  Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blank_and_reasoning_only_replies_cannot_complete_a_side_question() {
  let harness = Harness::new().await;
  let mut receiver = harness.pump.subscribe();
  for block in [faux_text(" \n\t"), faux_thinking("private")] {
    harness
      .fixture
      .faux
      .append_responses(vec![faux_assistant_message(
        block,
        FauxAssistantMessageOptions::default(),
      )
      .into()]);
    let response = harness.manager.start(&start_payload("sq-1", "client-1"));
    assert!(response.success, "{response:?}");
    settled(&harness.manager).await;
    let events = drain(&mut receiver);
    assert_eq!(statuses(&events), ["running", "error"]);
    assert!(events.iter().all(|event| event["answer"] == ""));
    assert_eq!(
      events[1]["errorMessage"],
      "The side question ended without an answer"
    );
  }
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
  let blank = detached.start(&json!({ "sideQuestionId": "a", "question": " \n\t" }));
  assert_eq!(blank.error.as_deref(), Some("Question cannot be empty"));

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
  assert!(lock_registry(&harness.manager.registry).runs.is_empty());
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

#[tokio::test]
async fn same_id_restart_after_the_cancelled_event_is_admitted() {
  let harness = Harness::new().await;
  let gate = Arc::new(tokio::sync::Notify::new());
  let mut receiver = harness.pump.subscribe();
  start_parked(&harness, "sq-1", "client-1", Some(Arc::clone(&gate))).await;
  harness.manager.abort_for_client("client-1");

  settled(&harness.manager).await;
  assert_eq!(statuses(&drain(&mut receiver)), ["running", "cancelled"]);

  harness.fixture.faux.append_responses(vec![answer("A")]);
  let restart = harness.manager.start(&start_payload("sq-1", "client-1"));
  assert!(restart.success, "same-id restart after cancel: {restart:?}");
  gate.notify_one();
  settled(&harness.manager).await;
  let events = drain(&mut receiver);
  assert_eq!(statuses(&events), ["running", "running", "complete"]);
  assert_eq!(events[2]["answer"], "A");
  harness.close().await;
}

#[tokio::test]
async fn session_replacement_retires_the_old_question_before_id_reuse() -> anyhow::Result<()> {
  let harness = Harness::new().await;
  let replacement = Fixture::new();
  let next = hosted(&replacement).await;
  let gate = Arc::new(tokio::sync::Notify::new());
  let mut receiver = harness.pump.subscribe();
  start_parked(&harness, "sq-1", "client-1", Some(Arc::clone(&gate))).await;
  let transition = harness.manager.suspend();
  let previous = harness
    .slot
    .replace(next)
    .ok_or_else(|| anyhow::anyhow!("missing old session"))?;
  let payload = start_payload("sq-1", "client-1");
  assert!(!harness.manager.start(&payload).success);
  assert_eq!(statuses(&drain(&mut receiver)), ["running", "cancelled"]);
  drop(transition);
  replacement.faux.append_responses(vec![answer("B")]);
  assert!(harness.manager.start(&payload).success);
  gate.notify_one();
  settled(&harness.manager).await;
  let events = drain(&mut receiver);
  assert_eq!(statuses(&events), ["running", "running", "complete"]);
  assert_eq!(events[2]["answer"], "B");
  previous.close(cx()).await?;
  harness.close().await;
  Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_provider_failure_with_no_detail_still_reports_a_visible_error() {
  let harness = Harness::new().await;
  let mut receiver = harness.pump.subscribe();
  let failure = faux_assistant_message(
    "",
    FauxAssistantMessageOptions {
      stop_reason: Some(StopReason::Error),
      error_message: Some(" \n".to_string()),
      ..FauxAssistantMessageOptions::default()
    },
  );
  harness.fixture.faux.append_responses(vec![failure.into()]);
  let response = harness.manager.start(&start_payload("sq-1", "client-1"));
  assert!(response.success, "{response:?}");
  settled(&harness.manager).await;
  let events = drain(&mut receiver);
  assert_eq!(statuses(&events), ["running", "error"]);
  assert_eq!(events[1]["errorMessage"], "Side question failed");
  harness.close().await;
}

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
    assert_eq!(get_declared_tools(context.messages()), Vec::<Tool>::new());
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
