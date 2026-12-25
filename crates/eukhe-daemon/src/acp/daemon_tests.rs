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
  cancelling.session.as_mut().unwrap().cancelling = true;
  let cancelling = Arc::new(Mutex::new(cancelling));
  assert_eq!(
    admit_prompt(&json!({ "sessionId": "acp-1" }), &cancelling)
      .await
      .unwrap_err()
      .to_string(),
    "ACP session is cancelling: acp-1"
  );

  let mut failed = state(Some(hosted_session()));
  failed.session.as_mut().unwrap().stop_failure = Some(Arc::new(DaemonCommandError::Refused {
    message: Some("boom".to_string()),
  }));
  failed.session.as_mut().unwrap().turn = Some(ActiveTurn {
    admission_id: "prompt-admission:1".to_string(),
    cancelled: false,
  });
  let failed = Arc::new(Mutex::new(failed));
  assert_eq!(
    admit_prompt(&json!({ "sessionId": "acp-1" }), &failed)
      .await
      .unwrap_err()
      .to_string(),
    "ACP session stop failed: boom"
  );

  let clean = Arc::new(Mutex::new(state(Some(hosted_session()))));
  let admitted = admit_prompt(&json!({ "sessionId": "acp-1" }), &clean)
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
  running.session.as_mut().unwrap().turn = Some(ActiveTurn {
    admission_id: "prompt-admission:1".to_string(),
    cancelled: false,
  });
  let CancelOrder::Armed(stop) = arm_cancel_locked("acp-1", &mut running) else {
    panic!("a running turn arms its stop");
  };
  assert_eq!(stop.admission_id.as_deref(), Some("prompt-admission:1"));
  let turn = running.session.as_ref().unwrap().turn.as_ref().unwrap();
  assert!(turn.cancelled);
  assert!(running.session.as_ref().unwrap().cancelling);
  assert!(running.session.as_ref().unwrap().cancel_task.is_some());

  let mut idle = state(Some(hosted_session()));
  assert!(matches!(
    arm_cancel_locked("acp-1", &mut idle),
    CancelOrder::None
  ));
  assert!(idle.session.as_ref().unwrap().turn.is_none());

  let mut failed = state(Some(hosted_session()));
  failed.session.as_mut().unwrap().stop_failure = Some(Arc::new(DaemonCommandError::Refused {
    message: Some("boom".to_string()),
  }));
  let CancelOrder::Armed(stop) = arm_cancel_locked("acp-1", &mut failed) else {
    panic!("a stop failure arms the retry");
  };
  assert!(stop.admission_id.is_none());
  assert!(failed.session.as_ref().unwrap().turn.is_none());
  assert!(failed.session.as_ref().unwrap().cancelling);
  assert!(failed.session.as_ref().unwrap().cancel_task.is_some());
}

#[test]
fn a_cancel_while_a_stop_runs_never_arms_a_second_stop() {
  let mut stopping = state(Some(hosted_session()));
  stopping.session.as_mut().unwrap().cancelling = true;
  stopping.session.as_mut().unwrap().turn = Some(ActiveTurn {
    admission_id: "prompt-admission:1".to_string(),
    cancelled: true,
  });
  assert!(matches!(
    arm_cancel_locked("acp-1", &mut stopping),
    CancelOrder::None
  ));
}
