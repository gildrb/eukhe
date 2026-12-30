use super::stop::arm_cancel_locked;
use super::*;

fn hosted_session() -> HostedSession {
  let (sink, _drain) = mpsc::unbounded_channel();
  HostedSession::new(
    DaemonSession {
      active_session_id: "daemon-1".to_string(),
      session_id: "acp-1".to_string(),
      session_file: None,
      lifecycle: DaemonSessionLifecycle::ClientOwned,
      cwd: PathBuf::from("/tmp"),
    },
    UpdateProducer::new("acp-1", sink),
    Arc::new(HostedConfig {
      queue: tokio::sync::Mutex::new(()),
      published: tokio::sync::Mutex::new(Vec::new()),
      models: tokio::sync::Mutex::new(Vec::new()),
    }),
    WireMappingState::default(),
  )
}

fn state(session: Option<HostedSession>) -> DaemonAcpState {
  DaemonAcpState {
    session,
    ..DaemonAcpState::default()
  }
}

#[tokio::test]
async fn eof_waits_for_a_reserved_close_before_taking_the_session() {
  let state = Arc::new(Mutex::new(state(Some(hosted_session()))));
  let order = frame_order_prefix(
    Incoming::Request {
      id: json!(1),
      method: "session/close".to_string(),
      params: json!({ "sessionId": "acp-1" }),
    },
    &state,
  )
  .await;
  let FrameOrder::Close { done, .. } = order else {
    panic!("the close should reserve its stop");
  };
  let eof = tokio::spawn({
    let state = Arc::clone(&state);
    async move {
      wait_for_session_close(&state).await;
      state.lock().await.session.take().is_some()
    }
  });
  tokio::task::yield_now().await;
  assert!(
    !eof.is_finished(),
    "EOF must not take the session before close finishes"
  );
  assert!(state.lock().await.session.is_some());
  done.send(true).unwrap();
  state.lock().await.session_close_done = None;
  assert!(eof.await.unwrap());

  // A close can settle before EOF checks the state. No stale watch
  // should be awaited, and the hosted session is still available.
  let (done, mut done_rx) = tokio::sync::watch::channel(false);
  let settled = Arc::new(Mutex::new(self::state(Some(hosted_session()))));
  done.send(true).unwrap();
  assert!(*done_rx.borrow_and_update());
  settled.lock().await.session_close_done = Some(done_rx);
  tokio::time::timeout(
    std::time::Duration::from_secs(2),
    wait_for_session_close(&settled),
  )
  .await
  .expect("an already completed close must not strand EOF");
}

#[tokio::test]
async fn admit_prompt_matches_the_ts_refusal_order() {
  let none = Arc::new(Mutex::new(state(None)));
  assert_eq!(
    admit_prompt(&json!({ "sessionId": "nope" }), &none)
      .await
      .unwrap_err()
      .to_string(),
    "Unknown ACP session: nope"
  );

  let closing = Arc::new(Mutex::new({
    let mut state = state(Some(hosted_session()));
    let (_done_tx, done_rx) = tokio::sync::watch::channel(false);
    state.session_close_done = Some(done_rx);
    state
  }));
  assert_eq!(
    admit_prompt(&json!({ "sessionId": "acp-1" }), &closing)
      .await
      .unwrap_err()
      .to_string(),
    "ACP session is closing: acp-1"
  );

  let mut cancelling = state(Some(hosted_session()));
  cancelling.session.as_mut().unwrap().turn = TurnState::Cancelling {
    admission_id: None,
    cancel_task: None,
  };
  let cancelling = Arc::new(Mutex::new(cancelling));
  assert_eq!(
    admit_prompt(&json!({ "sessionId": "acp-1" }), &cancelling)
      .await
      .unwrap_err()
      .to_string(),
    "ACP session is cancelling: acp-1"
  );

  let mut failed = state(Some(hosted_session()));
  failed.session.as_mut().unwrap().turn = TurnState::StopFailed {
    error: Arc::new(DaemonCommandError::Refused {
      message: Some("boom".to_string()),
    }),
    admission_id: Some("prompt-admission:1".to_string()),
  };
  let failed = Arc::new(Mutex::new(failed));
  assert_eq!(
    admit_prompt(&json!({ "sessionId": "acp-1" }), &failed)
      .await
      .unwrap_err()
      .to_string(),
    "ACP session stop failed: boom"
  );

  let clean = Arc::new(Mutex::new(state(Some(hosted_session()))));
  let (admitted, _done) = admit_prompt(&json!({ "sessionId": "acp-1" }), &clean)
    .await
    .unwrap();
  assert!(admitted.starts_with("prompt-admission:"));
  assert_eq!(
    admit_prompt(&json!({ "sessionId": "acp-1" }), &clean)
      .await
      .unwrap_err()
      .to_string(),
    "A prompt turn is already running for this ACP session"
  );
}

#[test]
fn arm_cancel_arms_a_running_turn_a_stop_retry_or_nothing() {
  let mut running = state(Some(hosted_session()));
  running.session.as_mut().unwrap().turn = TurnState::Running {
    admission_id: "prompt-admission:1".to_string(),
  };
  let CancelOrder::Armed(stop) = arm_cancel_locked("acp-1", &mut running) else {
    panic!("a running turn arms its stop");
  };
  assert_eq!(stop.admission_id.as_deref(), Some("prompt-admission:1"));
  assert!(matches!(
    &running.session.as_ref().unwrap().turn,
    TurnState::Cancelling {
      admission_id: Some(admission_id),
      cancel_task: Some(_),
    } if admission_id == "prompt-admission:1"
  ));

  let mut idle = state(Some(hosted_session()));
  assert!(matches!(
    arm_cancel_locked("acp-1", &mut idle),
    CancelOrder::None
  ));
  assert!(matches!(
    idle.session.as_ref().unwrap().turn,
    TurnState::Idle
  ));

  let mut failed = state(Some(hosted_session()));
  failed.session.as_mut().unwrap().turn = TurnState::StopFailed {
    error: Arc::new(DaemonCommandError::Refused {
      message: Some("boom".to_string()),
    }),
    admission_id: None,
  };
  let CancelOrder::Armed(stop) = arm_cancel_locked("acp-1", &mut failed) else {
    panic!("a stop failure arms the retry");
  };
  assert!(stop.admission_id.is_none());
  assert!(matches!(
    &failed.session.as_ref().unwrap().turn,
    TurnState::Cancelling {
      admission_id: None,
      cancel_task: Some(_),
    }
  ));
}

#[test]
fn a_cancel_while_a_stop_runs_never_arms_a_second_stop() {
  let mut stopping = state(Some(hosted_session()));
  stopping.session.as_mut().unwrap().turn = TurnState::Cancelling {
    admission_id: Some("prompt-admission:1".to_string()),
    cancel_task: None,
  };
  assert!(matches!(
    arm_cancel_locked("acp-1", &mut stopping),
    CancelOrder::None
  ));
}

#[tokio::test]
async fn a_cancel_queued_behind_close_cannot_stop_a_resumed_turn() {
  let mut closing = state(Some(hosted_session()));
  let (_done, watch) = tokio::sync::watch::channel(false);
  closing.session_close_done = Some(watch);
  let shared = Arc::new(Mutex::new(closing));
  let params = json!({ "sessionId": "acp-1" });
  let CancelOrder::WaitForClose {
    session_id,
    producer,
  } = cancel_order(&params, &shared).await
  else {
    panic!("a cancel while closing must wait for the outcome");
  };
  *shared.lock().await = state(Some(hosted_session()));
  let (id, _done) = admit_prompt(&params, &shared).await.unwrap();
  let mut guard = shared.lock().await;
  let order = stop::retry_cancel(&session_id, &producer, &mut guard);
  assert!(matches!(order, CancelOrder::None));
  assert!(!turn_cancelled(&guard, &id));
}

#[test]
fn a_replacement_worker_must_match_the_attachment_and_be_pinned_before_publishing() {
  let mut hosted = hosted_session();
  hosted.session_file = Some("/a/acp-1".to_string());
  let mut binding = json!({
    "previousActiveSessionId": "daemon-1",
    "activeSessionId": "daemon-2",
    "sessionId": "acp-1",
    "sessionFile": "/b/acp-1"
  });
  hosted.note_binding(&binding);
  assert!(hosted.accepts_worker("daemon-1"));
  assert!(!hosted.accepts_worker("daemon-2"));
  binding["sessionFile"] = json!("/a/acp-1");
  hosted.note_binding(&binding);
  assert!(!hosted.accepts_worker("daemon-1"));
  assert!(!hosted.accepts_worker("daemon-2"));
}

#[tokio::test]
async fn late_assistant_events_cannot_replace_the_settled_answer_or_stop_reason() {
  let mut hosted = hosted_session();
  hosted.turn = TurnState::Running {
    admission_id: "one".into(),
  };
  let message = |text: &str, reason: &str| {
    json!({
      "type": "message_end",
      "message": { "role": "assistant", "content": [{"type": "text", "text": text}], "stopReason": reason }
    })
  };
  let id = hosted.producer.begin_prompt().await;
  let input = |id: &str| {
    json!({
      "type": "message_end",
      "message": { "role": "user", "admissionId": id, "content": "same text" }
    })
  };
  assert!(!hosted.accepts_event(&input("earlier"), id));
  assert!(!hosted.accepts_event(&message("earlier answer", "length"), id));
  assert!(!hosted.accepts_event(&input("one"), id));
  assert!(hosted.accepts_event(&message("mine", "stop"), id));
  assert!(!hosted.accepts_event(&input("other"), id));
  assert!(!hosted.accepts_event(&message("overlap", "length"), id));
  hosted.producer.finish_prompt(id).await;
  let late = hosted.producer.active_prompt_turn().await;
  assert!(!hosted.accepts_event(&message("other turn", "length"), late));
  assert_eq!(hosted.turn_answer.as_deref(), Some("mine"));
  assert_eq!(
    hosted.assistant_stop_reason,
    Some(eukhe_types::ai::StopReason::Stop)
  );
}
