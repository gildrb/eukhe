use super::*;
use serde_json::json;
use tokio::net::{UnixListener, UnixStream};

fn list_command() -> DaemonCommand {
  DaemonCommand::List {
    id: None,
    all: None,
    cwd: None,
    session_dir: None,
    include_client_owned: None,
    rest: Map::default(),
  }
}

async fn greet(listener: &UnixListener) -> UnixStream {
  let (mut stream, _) = listener.accept().await.expect("accept");
  let hello = json!({
      "type": "daemon_hello",
      "protocol": { "name": "eukhe.daemon", "version": 7 },
      "clientId": "srv",
      "serverCapabilities": [],
  });
  stream
    .write_all(format!("{hello}\n").as_bytes())
    .await
    .unwrap();
  stream
}

async fn assert_turn_end(events: &mut mpsc::UnboundedReceiver<DaemonClientEvent>, wait: Duration) {
  let event = tokio::time::timeout(wait, events.recv())
    .await
    .unwrap()
    .unwrap();
  assert!(
    matches!(
        &event,
        DaemonClientEvent::SessionEvent { event, .. }
            if matches!(**event, SessionEvent::TurnEnd { .. })
    ),
    "unexpected event: {event:?}"
  );
}

/// Minimal scripted supervisor used by client tests: hello on connect,
/// canned responses keyed by command type.
async fn spawn_mock_daemon(listener: UnixListener) {
  let (reader, mut writer) = greet(&listener).await.into_split();
  let mut lines = BufReader::new(reader).lines();
  while let Ok(Some(line)) = lines.next_line().await {
    let envelope: Value = serde_json::from_str(line.trim()).unwrap();
    let id = envelope["id"].as_str().unwrap().to_string();
    let command_type = envelope["command"]["type"].as_str().unwrap();
    if command_type == "prompt" {
      // Stream an event before the response, like the real worker.
      let event = json!({
          "type": "session_event",
          "activeSessionId": "s1",
          "event": { "type": "turn_end" },
      });
      let mut payload = serde_json::to_string(&event).unwrap();
      payload.push('\n');
      writer.write_all(payload.as_bytes()).await.unwrap();
    }
    let response = json!({
        "type": "response",
        "id": id,
        "command": command_type,
        "success": true,
        "data": { "ok": true },
    });
    let mut payload = serde_json::to_string(&response).unwrap();
    payload.push('\n');
    writer.write_all(payload.as_bytes()).await.unwrap();
  }
}

fn empty_prompt_input() -> eukhe_types::daemon::PromptInput {
  eukhe_types::daemon::PromptInput {
    content: None,
    images: None,
    streaming_behavior: None,
    queue_if_busy: None,
    expand_prompt_templates: None,
    source: None,
    agent_message_id: None,
    custom_message: None,
    queue_key: None,
    prefix_messages: None,
    admission_id: None,
    rlm_notice_nonce: None,
    reply_to: None,
  }
}

#[tokio::test]
async fn handshake_and_request_round_trip() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = UnixListener::bind(&socket).unwrap();
  tokio::spawn(async move { spawn_mock_daemon(listener).await });

  let (client, mut events) = DaemonClient::connect(&socket).await.unwrap();
  assert_eq!(client.protocol().version, 7);
  let data = client.request_ok(list_command()).await.unwrap();
  assert_eq!(data["ok"], true);

  // A session event frames arrives out of band, ahead of its response.
  client
    .request_ok(DaemonCommand::Prompt {
      id: None,
      active_session_id: "s1".to_string(),
      message: "hi".to_string(),
      input: empty_prompt_input(),
      rest: Map::default(),
    })
    .await
    .unwrap();
  assert_turn_end(&mut events, Duration::from_secs(2)).await;
  client.close();
}

#[tokio::test]
async fn a_named_client_is_its_name_and_pid_to_the_daemon() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = UnixListener::bind(&socket).unwrap();
  let (seen_tx, seen_rx) = oneshot::channel::<Value>();
  tokio::spawn(async move {
    let (stream, _) = listener.accept().await.unwrap();
    let (reader, mut writer) = stream.into_split();
    let hello = json!({
        "type": "daemon_hello",
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "serverCapabilities": [],
    });
    writer
      .write_all(format!("{hello}\n").as_bytes())
      .await
      .unwrap();
    let mut line = String::new();
    BufReader::new(reader).read_line(&mut line).await.unwrap();
    let _ = seen_tx.send(serde_json::from_str(line.trim()).unwrap());
  });

  let (client, _events) = DaemonClient::connect_named(&socket, "local-studio")
    .await
    .unwrap();
  let requester = client.clone();
  let request = tokio::spawn(async move { requester.request(list_command()).await });
  let envelope = seen_rx.await.unwrap();
  assert_eq!(
    envelope["clientId"],
    json!(format!("local-studio:{}", std::process::id()))
  );
  request.abort();
  client.close();
}

#[tokio::test]
async fn request_timeout_reports_socket() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = UnixListener::bind(&socket).unwrap();
  // A daemon that sends hello but never answers commands.
  tokio::spawn(async move {
    let _stream = greet(&listener).await;
    std::future::pending::<()>().await;
  });
  let (client, _events) = DaemonClient::connect(&socket).await.unwrap();
  let error = client
    .request_with_timeout(list_command(), 100)
    .await
    .unwrap_err();
  assert!(
    error.to_string().contains("Timed out after"),
    "unexpected error: {error}"
  );
  assert!(error
    .to_string()
    .contains(socket.display().to_string().as_str()));
  // A transport failure is never a rejection.
  assert!(client.shared.pending.lock().unwrap().is_empty());
  client.close();
  assert!(!is_daemon_rejection(&error));
}

/// `request_ok_with_timeout` holds the caller's budget, not the command
/// class default (a `prompt` defaults to the 30 s short route): a silent
/// daemon times the request out at the caller's bound. An answered
/// refusal surfaces as the typed rejection, like `request_ok`.
#[tokio::test]
async fn request_ok_with_timeout_holds_the_callers_budget_and_types_refusals() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = UnixListener::bind(&socket).unwrap();
  // A daemon that refuses `list` and never answers `prompt`.
  tokio::spawn(async move {
    let (reader, mut writer) = greet(&listener).await.into_split();
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
      let envelope: Value = serde_json::from_str(line.trim()).unwrap();
      if envelope["command"]["type"] != "list" {
        continue;
      }
      let mut refusal = json!({
          "type": "response",
          "id": envelope["id"],
          "command": "list",
          "success": false,
          "error": "boom",
      })
      .to_string();
      refusal.push('\n');
      writer.write_all(refusal.as_bytes()).await.unwrap();
    }
  });
  let (client, _events) = DaemonClient::connect(&socket).await.unwrap();
  let error = client
    .request_ok_with_timeout(
      DaemonCommand::Prompt {
        id: None,
        active_session_id: "s1".to_string(),
        message: "/compact".to_string(),
        input: empty_prompt_input(),
        rest: Map::default(),
      },
      100,
    )
    .await
    .unwrap_err();
  assert!(
    error.to_string().contains("Timed out after 100ms"),
    "unexpected error: {error}"
  );
  assert!(is_daemon_timeout(&error));
  let refusal = client
    .request_ok_with_timeout(list_command(), 5_000)
    .await
    .unwrap_err();
  assert!(is_daemon_rejection(&refusal), "unexpected error: {refusal}");
  assert!(
    refusal.to_string().contains("boom"),
    "unexpected error: {refusal}"
  );
  client.close();
}

#[tokio::test]
async fn a_request_after_the_reader_died_refuses_instead_of_riding_the_budget() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = UnixListener::bind(&socket).unwrap();
  // A daemon that greets, then drops the socket: the client's reader
  // task ends and its close-time failure pass runs.
  tokio::spawn(async move {
    drop(greet(&listener).await);
  });
  let (client, _events) = DaemonClient::connect(&socket).await.unwrap();
  // Observable readiness: wait for the reader's death watch before
  // sending (the failure pass has run by then, so the request would
  // register after it -- the exact race the refusal closes).
  let mut reader_dead = client.reader_dead();
  tokio::time::timeout(Duration::from_secs(5), async {
    while !*reader_dead.borrow_and_update() {
      reader_dead
        .changed()
        .await
        .expect("the death watch stays live");
    }
  })
  .await
  .expect("the reader death watch fires when the socket closes");
  // A request budget far beyond the refusal bound: without the
  // refusal the send would ride it out and this await would outlive
  // the one-second failure bound.
  let error = tokio::time::timeout(
    Duration::from_secs(1),
    client.request_with_timeout(list_command(), 30_000),
  )
  .await
  .expect("a dead reader refuses the send instead of riding the budget")
  .unwrap_err();
  assert!(
    error
      .to_string()
      .contains("the daemon connection is closed"),
    "unexpected error: {error}"
  );
  assert!(error
    .to_string()
    .contains(socket.display().to_string().as_str()));
  // The refusal is a transport failure: transient for the submit
  // path (the pane stays mounted for the reconnect driver), never
  // a daemon rejection.
  assert!(is_daemon_unreachable(&error));
  assert!(!is_daemon_rejection(&error));
}

#[test]
fn failed_response_is_a_typed_rejection() {
  let response = DaemonResponse {
    id: None,
    command: "prompt".to_string(),
    success: false,
    data: None,
    error: Some("Prompt cannot be empty".to_string()),
    error_info: None,
  };
  let error = response_data_or_error("prompt", response).unwrap_err();
  assert!(is_daemon_rejection(&error));
  let rejection = error
    .downcast_ref::<RequestRejected>()
    .expect("typed rejection");
  assert_eq!(rejection.command, "prompt");
  assert_eq!(rejection.message, "Prompt cannot be empty");
  // The rendered message is byte-identical to the pre-typed string.
  assert_eq!(
    rejection.to_string(),
    "the daemon rejected the prompt request: Prompt cannot be empty"
  );
}

/// The cross-view layout handoff's live-sequence tracker keys the
/// stash on the LATEST sequence the worker reported, so the
/// session-event frame's `meta.sequence` must ride the parsed event
/// (`view::handoff`): a turn during the run advances the tracker past
/// the run's own attach value, and the post-turn sojourn re-entry
/// matches the value the next attach reports.
#[test]
fn session_event_parses_the_meta_sequence_for_the_handoff_tracker() {
  let with_sequence = json!({
      "type": "session_event",
      "activeSessionId": "sess-1",
      "event": { "type": "turn_end" },
      "meta": {
          "id": "sess-1:41",
          "sequence": 41,
          "cursor": { "generation": "g-1", "sequence": 41 }
      }
  });
  let sequence = |frame: Value| match client_event_from_json(frame.to_string().as_bytes()) {
    Some(DaemonClientEvent::SessionEvent { meta_sequence, .. }) => meta_sequence,
    other => panic!("the frame must parse as a session event: {other:?}"),
  };
  assert_eq!(sequence(with_sequence), 41);
  // The cursor's sequence is the fallback shape; a frame without
  // either collapses to zero (the tracker's monotonic max ignores
  // it - an unkeyed event never lowers the tracked sequence).
  let cursor_only = json!({
      "type": "session_event",
      "activeSessionId": "sess-1",
      "event": { "type": "turn_end" },
      "meta": { "cursor": { "generation": "g-1", "sequence": 12 } }
  });
  assert_eq!(sequence(cursor_only), 12);
  let no_meta = json!({
      "type": "session_event",
      "activeSessionId": "sess-1",
      "event": { "type": "turn_end" }
  });
  assert_eq!(sequence(no_meta), 0);
}

#[test]
fn plain_errors_are_not_rejections() {
  let error = anyhow!("the daemon connection is closed");
  assert!(!is_daemon_rejection(&error));
}

/// The session-addressed lanes' kernel-not-running refusal (the
/// `/factory off` guard's definitive-zero class): the exact wire string
/// classifies through the plain-message predicate, and no other refusal
/// does -- the guard's zero read must not fire on an unknown-command or
/// initializing refusal, which stay unreadable and fail closed.
#[test]
fn kernel_not_running_refusal_round_trips_the_wire() {
  let line = serde_json::from_str::<DaemonResponse>(
        r#"{"type":"response","command":"factory_activity","success":false,"error":"Kernel is not running"}"#,
    )
    .expect("refusal parses");
  let error = response_data_or_error("factory_activity", line).unwrap_err();
  assert!(is_kernel_not_running(&error));
  // A refusal that merely embeds the phrase is not the class.
  let wrapped = serde_json::from_str::<DaemonResponse>(
        r#"{"type":"response","command":"factory_activity","success":false,"error":"the session reports: Kernel is not running for this lane"}"#,
    )
    .expect("unrelated refusal parses");
  let error = response_data_or_error("factory_activity", wrapped).unwrap_err();
  assert!(!is_kernel_not_running(&error));
  // The adjacent unreadable classes never classify as the zero read.
  for message in [
    "Session is still initializing",
    "Unknown worker command: factory_activity",
  ] {
    let unrelated = serde_json::from_str::<DaemonResponse>(&format!(
      r#"{{"type":"response","command":"factory_activity","success":false,"error":"{message}"}}"#
    ))
    .expect("unrelated refusal parses");
    let error = response_data_or_error("factory_activity", unrelated).unwrap_err();
    assert!(!is_kernel_not_running(&error), "{message}");
  }
  // A transport failure is not a refusal at all.
  let plain = anyhow!("the daemon connection is closed");
  assert!(!is_kernel_not_running(&plain));
}

#[test]
fn fail_pending_resolves_a_transport_failure_not_a_refusal() {
  // The reader task's dead-connection failure must stay on the
  // transport half of the pending channel: a closed socket can never
  // masquerade as a daemon refusal and keep the UI alive.
  let shared = Shared::default();
  let rx = shared.register("daemon_1".to_string());
  shared.fail_pending("daemon_", "the daemon connection closed");
  let error = rx.blocking_recv().unwrap().unwrap_err();
  assert!(!is_daemon_rejection(&error));
  assert_eq!(error.to_string(), "the daemon connection closed");
}

#[tokio::test]
async fn dropping_a_superseded_request_preserves_the_new_request_with_its_id() {
  let shared = Shared::default();
  let id = "daemon_reused";
  let old = PendingRequest {
    shared: &shared,
    id,
    reply: shared.register(id.to_string()),
  };
  let current = PendingRequest {
    shared: &shared,
    id,
    reply: shared.register(id.to_string()),
  };
  drop(old);
  shared.resolve(id, br#"{"type":"response","id":"daemon_reused","command":"list","success":true,"data":{"ok":true}}"#);
  let response = current
    .wait(1_000, "mock.sock", "daemon", "closed")
    .await
    .unwrap();
  assert_eq!(response.data, Some(json!({ "ok": true })));
}

#[tokio::test]
async fn close_cancels_pending_and_sends_eof_with_client_clones_alive() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = UnixListener::bind(&socket).unwrap();
  let (received_tx, received_rx) = oneshot::channel();
  let peer = tokio::spawn(async move {
    let (reader, _writer) = greet(&listener).await.into_split();
    let mut lines = BufReader::new(reader).lines();
    assert!(lines.next_line().await.unwrap().is_some());
    received_tx.send(()).unwrap();
    assert!(
      lines.next_line().await.unwrap().is_none(),
      "close must send EOF, not an empty line"
    );
  });
  let (client, mut events) = DaemonClient::connect(&socket).await.unwrap();
  let clone = client.clone();
  let request = tokio::spawn({
    let client = client.clone();
    async move { client.request(list_command()).await }
  });
  received_rx.await.unwrap();
  client.close();
  tokio::time::timeout(Duration::from_secs(1), async {
    let error = request.await.unwrap().unwrap_err();
    assert!(is_daemon_unreachable(&error), "{error}");
    peer.await.unwrap();
    assert!(events.recv().await.is_none());
    assert!(clone.request(list_command()).await.is_err());
  })
  .await
  .expect("close terminates both pumps without waiting for clones or request deadlines");
  assert!(client.shared.pending.lock().unwrap().is_empty());
}

#[tokio::test]
async fn dropping_a_request_releases_its_pending_slot_without_closing_the_connection() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = UnixListener::bind(&socket).unwrap();
  let (received_tx, received_rx) = oneshot::channel();
  let (release_tx, release_rx) = oneshot::channel();
  let peer = tokio::spawn(async move {
    let (reader, mut writer) = greet(&listener).await.into_split();
    let mut lines = BufReader::new(reader).lines();
    let first: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
    received_tx.send(()).unwrap();
    release_rx.await.unwrap();
    // A canceled request can still execute. Its late response must not
    // resolve the next request or cause that command to be replayed.
    let second: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
    for envelope in [first, second] {
      let response = json!({
        "type": "response",
        "id": envelope["id"],
        "command": "list",
        "success": true,
        "data": envelope["id"],
      });
      writer
        .write_all(format!("{response}\n").as_bytes())
        .await
        .unwrap();
    }
    assert!(lines.next_line().await.unwrap().is_none());
  });
  let (client, _events) = DaemonClient::connect(&socket).await.unwrap();
  let request = tokio::spawn({
    let client = client.clone();
    async move { client.request(list_command()).await }
  });
  received_rx.await.unwrap();
  request.abort();
  assert!(request.await.unwrap_err().is_cancelled());
  assert!(client.shared.pending.lock().unwrap().is_empty());
  assert!(!client.connection.is_closed());
  release_tx.send(()).unwrap();
  let response = client.request(list_command()).await.unwrap();
  assert_eq!(response.data, Some(json!("daemon_2")));
  client.close();
  peer.await.unwrap();
}

/// A scripted worker socket for the direct-link tests: hello frame,
/// `peer_auth` acceptance, one attach response, then one streamed event.
async fn spawn_mock_worker(listener: tokio::net::UnixListener) {
  use tokio::io::{AsyncReadExt, AsyncWriteExt};

  let (stream, _) = listener.accept().await.expect("worker accept");
  let (mut reader, mut writer) = stream.into_split();
  let hello = eukhe_types::daemon::framing::encode_private_frame(
    &serde_json::json!({ "kind": "outbound", "outboundType": "daemon_hello" }),
    br#"{"type":"daemon_hello","protocol":{"name":"eukhe.daemon","version":7}}"#,
    eukhe_types::daemon::framing::DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .unwrap();
  writer.write_all(&hello).await.unwrap();

  let mut pending = Vec::new();
  let mut chunk = [0u8; 4096];
  let mut attached = false;
  loop {
    let read = reader.read(&mut chunk).await.expect("worker read");
    if read == 0 {
      break;
    }
    pending.extend_from_slice(&chunk[..read]);
    let mut decoder = eukhe_types::daemon::framing::PrivateFrameDecoder::new(
      eukhe_types::daemon::framing::DEFAULT_PRIVATE_FRAME_LIMITS,
    );
    let frames = decoder.push(&pending).expect("decode frames");
    pending.clear();
    for frame in frames {
      let command_type = frame.header["commandType"].as_str().unwrap_or_default();
      let request_id = frame.header["requestId"].as_str().unwrap_or_default();
      let (success, data) = match command_type {
        "peer_auth" => (
          true,
          Some(serde_json::json!({
              "workerInstanceId": "inst-1",
              "activeSessionId": "s1",
              "purpose": "session_client",
          })),
        ),
        "attach" => {
          attached = true;
          (
            true,
            Some(serde_json::json!({
                "activeSessionId": "s1",
                "snapshot": { "messages": [], "summary": {} },
            })),
          )
        }
        "get_state" => (
          true,
          Some(serde_json::json!({ "id": "s1", "activity": "idle" })),
        ),
        _ => (false, None),
      };
      let response = serde_json::json!({
          "id": request_id,
          "type": "response",
          "command": command_type,
          "success": success,
          "data": data,
      });
      let frame = eukhe_types::daemon::framing::encode_private_frame(
        &serde_json::json!({
            "kind": "outbound",
            "requestId": request_id,
            "outboundType": "response",
        }),
        &serde_json::to_vec(&response).unwrap(),
        eukhe_types::daemon::framing::DEFAULT_PRIVATE_FRAME_LIMITS,
      )
      .unwrap();
      writer.write_all(&frame).await.unwrap();
    }
    if attached {
      // Stream one event, then wait for the client to close.
      let event = serde_json::json!({
          "type": "session_event",
          "activeSessionId": "s1",
          "event": { "type": "turn_end" },
      });
      let frame = eukhe_types::daemon::framing::encode_private_frame(
        &serde_json::json!({
            "kind": "outbound",
            "outboundType": "session_event",
            "activeSessionId": "s1",
        }),
        &serde_json::to_vec(&event).unwrap(),
        eukhe_types::daemon::framing::DEFAULT_PRIVATE_FRAME_LIMITS,
      )
      .unwrap();
      writer.write_all(&frame).await.unwrap();
      attached = false;
    }
  }
}

// One scripted scenario end to end (mock supervisor, mock worker, upgrade,
// attach, events); split, its steps would lose their shared state.
#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn direct_upgrade_routes_attach_and_streams_events() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let worker_socket = dir.path().join("w.sock");
  let listener = tokio::net::UnixListener::bind(&socket).unwrap();
  let worker_listener = tokio::net::UnixListener::bind(&worker_socket).unwrap();
  tokio::spawn(async move { spawn_mock_worker(worker_listener).await });

  // Scripted supervisor: advertises direct_peer_transport, answers the
  // ticket request with a ticket for the mock worker socket.
  let ticket_socket = worker_socket.clone();
  let supervisor = tokio::spawn(async move {
    let (stream, _) = listener.accept().await.expect("supervisor accept");
    let (reader, mut writer) = stream.into_split();
    let mut reader = tokio::io::BufReader::new(reader);
    let mut line = String::new();
    let hello = serde_json::json!({
        "type": "daemon_hello",
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "serverCapabilities": ["direct_peer_transport"],
    });
    writer
      .write_all(format!("{hello}\n").as_bytes())
      .await
      .unwrap();
    loop {
      line.clear();
      if reader.read_line(&mut line).await.unwrap() == 0 {
        break;
      }
      let envelope: serde_json::Value = serde_json::from_str(line.trim()).unwrap();
      let id = envelope["id"].as_str().unwrap().to_string();
      let command_type = envelope["command"]["type"].as_str().unwrap();
      let response = if command_type == "get_direct_worker_transport" {
        let identity = eukhe_types::platform::socket_identity(&ticket_socket).unwrap();
        serde_json::json!({
            "type": "response",
            "id": id,
            "command": command_type,
            "success": true,
            "data": {
                "purpose": "session_client",
                "socketPath": ticket_socket.to_string_lossy(),
                "socketIdentity": { "dev": identity.dev, "ino": identity.ino },
                "workerInstanceId": "inst-1",
                "activeSessionId": "s1",
                "grantId": "g1",
                "token": "t",
                "expiresAt": "2999-01-01T00:00:00.000Z",
            },
        })
      } else {
        serde_json::json!({
            "type": "response",
            "id": id,
            "command": command_type,
            "success": true,
            "data": { "ok": true },
        })
      };
      writer
        .write_all(format!("{response}\n").as_bytes())
        .await
        .unwrap();
    }
  });

  let (client, mut events) = DaemonClient::connect(&socket).await.unwrap();
  assert!(
    client.supports_server_capability(DIRECT_PEER_TRANSPORT_CAPABILITY),
    "capability advertised"
  );
  assert!(client.upgrade_direct("s1").await.unwrap());
  assert_eq!(client.direct_session_id().as_deref(), Some("s1"));

  // The attach travels over the direct link and its event streams
  // from the worker socket through the same event channel.
  let data = client
    .request_ok(DaemonCommand::Attach {
      id: None,
      active_session_id: "s1".to_string(),
      client_id: None,
      client_kind: None,
      capabilities: None,
      resume_cursor: None,
      recovery_config: None,
      env: None,
      launch_env: None,
      rest: Map::default(),
    })
    .await
    .unwrap();
  assert_eq!(data["activeSessionId"], "s1");
  // The link survives across requests: a second session-plane request
  // still routes over the direct socket.
  let state = client
    .request_ok(DaemonCommand::GetState {
      id: None,
      active_session_id: "s1".to_string(),
      rest: Map::default(),
    })
    .await
    .unwrap();
  assert_eq!(state["id"], "s1");
  assert_turn_end(&mut events, Duration::from_secs(5)).await;
  client.close();
  let _ = supervisor.await;
}

/// A worker socket for session `s2` that holds its answer to the first
/// command after `peer_auth` until `release` fires, reporting the
/// command's arrival on `received`.
async fn spawn_held_worker(
  listener: UnixListener,
  received: oneshot::Sender<()>,
  release: oneshot::Receiver<()>,
) {
  use eukhe_types::daemon::framing;

  let response = |request_id: &str, command: &str, data: Value| {
    framing::encode_private_frame(
      &json!({ "kind": "outbound", "outboundType": "response", "requestId": request_id }),
      &serde_json::to_vec(&json!({
          "type": "response",
          "id": request_id,
          "command": command,
          "success": true,
          "data": data,
      }))
      .unwrap(),
      framing::DEFAULT_PRIVATE_FRAME_LIMITS,
    )
    .unwrap()
  };
  let (stream, _) = listener.accept().await.expect("worker accept");
  let (reader, mut writer) = stream.into_split();
  let mut reader = framing::PrivateFrameReader::new(reader, framing::DEFAULT_PRIVATE_FRAME_LIMITS);
  let hello = framing::encode_private_frame(
    &json!({ "kind": "outbound", "outboundType": "daemon_hello" }),
    br#"{"type":"daemon_hello","protocol":{"name":"eukhe.daemon","version":7}}"#,
    framing::DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .unwrap();
  writer.write_all(&hello).await.unwrap();
  let auth = reader.read_frame().await.unwrap().expect("peer_auth");
  let claim = json!({
      "workerInstanceId": "inst-1",
      "activeSessionId": "s2",
      "purpose": "session_client",
  });
  let auth_id = auth.header["requestId"].as_str().unwrap();
  writer
    .write_all(&response(auth_id, "peer_auth", claim))
    .await
    .unwrap();
  let Some(command) = reader.read_frame().await.unwrap() else {
    return;
  };
  received.send(()).unwrap();
  if release.await.is_err() {
    assert!(
      reader.read_frame().await.unwrap().is_none(),
      "closed client must send EOF"
    );
    return;
  }
  let command_id = command.header["requestId"].as_str().unwrap();
  let command_type = command.header["commandType"].as_str().unwrap();
  writer
    .write_all(&response(command_id, command_type, json!({ "id": "s2" })))
    .await
    .unwrap();
  // Hold the link open until the client closes it.
  let _ = reader.read_frame().await;
}

fn worker_ticket(socket: &Path) -> eukhe_types::daemon::DaemonPeerTransportTicket {
  eukhe_types::daemon::DaemonPeerTransportTicket {
    purpose: "session_client".to_string(),
    socket_path: socket.to_string_lossy().to_string(),
    socket_identity: eukhe_types::platform::socket_identity(socket).unwrap(),
    worker_instance_id: "inst-1".to_string(),
    active_session_id: "s2".to_string(),
    grant_id: "grant-s2".to_string(),
    token: "t".to_string(),
    expires_at: "2999-01-01T00:00:00.000Z".to_string(),
  }
}

fn state_command() -> DaemonCommand {
  DaemonCommand::GetState {
    id: None,
    active_session_id: "s2".to_string(),
    rest: Map::default(),
  }
}

#[tokio::test]
async fn direct_close_cancels_pending_and_sends_eof_with_link_and_client_clones_alive() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = UnixListener::bind(&socket).unwrap();
  let supervisor = tokio::spawn(spawn_mock_daemon(listener));
  let (client, mut events) = DaemonClient::connect(&socket).await.unwrap();
  let worker_socket = dir.path().join("worker.sock");
  let worker_listener = UnixListener::bind(&worker_socket).unwrap();
  let (received_tx, received_rx) = oneshot::channel();
  let (release_tx, release_rx) = oneshot::channel();
  let worker = tokio::spawn(spawn_held_worker(worker_listener, received_tx, release_rx));
  let link = connect_direct(
    worker_ticket(&worker_socket),
    Arc::clone(&client.shared),
    client.direct.event_sender().unwrap(),
  )
  .await
  .unwrap();
  client.direct.set_link(Some(link));
  let retained_link = client.direct.live_link().unwrap();
  let clone = client.clone();
  let request = tokio::spawn({
    let client = client.clone();
    async move { client.request(state_command()).await }
  });
  received_rx.await.unwrap();
  client.drop_direct();
  drop(release_tx);
  tokio::time::timeout(Duration::from_secs(1), async {
    let error = request.await.unwrap().unwrap_err();
    assert!(is_daemon_unreachable(&error), "{error}");
    worker.await.unwrap();
  })
  .await
  .expect("direct close terminates unanswered requests and the socket");
  assert!(!retained_link.is_alive());
  assert!(client.shared.pending.lock().unwrap().is_empty());
  // Session teardown does not cancel the still-live supervisor transport.
  assert!(clone.request(list_command()).await.unwrap().success);
  client.close();
  tokio::time::timeout(Duration::from_secs(1), async {
    supervisor.await.unwrap();
    assert!(
      events.recv().await.is_none(),
      "intentional close must not emit DirectLinkLost"
    );
  })
  .await
  .unwrap();
}

#[tokio::test]
async fn client_close_rejects_a_late_direct_upgrade_and_closes_its_socket() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = UnixListener::bind(&socket).unwrap();
  let supervisor = tokio::spawn(spawn_mock_daemon(listener));
  let (client, mut events) = DaemonClient::connect(&socket).await.unwrap();
  let worker_socket = dir.path().join("worker.sock");
  let worker_listener = UnixListener::bind(&worker_socket).unwrap();
  let (received_tx, received_rx) = oneshot::channel();
  let (_release_tx, release_rx) = oneshot::channel();
  let worker = tokio::spawn(spawn_held_worker(worker_listener, received_tx, release_rx));
  let link = connect_direct(
    worker_ticket(&worker_socket),
    Arc::clone(&client.shared),
    client.direct.event_sender().unwrap(),
  )
  .await
  .unwrap();
  client.close();
  assert!(!client.direct.set_link(Some(link)));
  assert_eq!(client.direct_session_id(), None);
  tokio::time::timeout(Duration::from_secs(1), async {
    worker.await.unwrap();
    assert!(
      received_rx.await.is_err(),
      "late upgrade must not send a command"
    );
    supervisor.await.unwrap();
    assert!(events.recv().await.is_none());
  })
  .await
  .expect("a rejected upgrade must close its authenticated socket");
}

#[tokio::test]
async fn direct_request_cancellation_and_deadline_release_pending_without_replay() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = UnixListener::bind(&socket).unwrap();
  let supervisor = tokio::spawn(spawn_mock_daemon(listener));
  let (client, _events) = DaemonClient::connect(&socket).await.unwrap();
  let worker_socket = dir.path().join("worker.sock");
  let worker_listener = UnixListener::bind(&worker_socket).unwrap();
  let (received_tx, received_rx) = oneshot::channel();
  let (release_tx, release_rx) = oneshot::channel();
  let worker = tokio::spawn(spawn_held_worker(worker_listener, received_tx, release_rx));
  let link = connect_direct(
    worker_ticket(&worker_socket),
    Arc::clone(&client.shared),
    client.direct.event_sender().unwrap(),
  )
  .await
  .unwrap();
  client.direct.set_link(Some(link));
  let request = tokio::spawn({
    let client = client.clone();
    async move { client.request(state_command()).await }
  });
  received_rx.await.unwrap();
  request.abort();
  assert!(request.await.unwrap_err().is_cancelled());
  assert!(client.shared.pending.lock().unwrap().is_empty());
  assert_eq!(client.direct_session_id().as_deref(), Some("s2"));
  // Nothing answers either command. Expiring one response budget must
  // neither retain its registration nor replay it through the supervisor.
  let error = client
    .request_with_timeout(state_command(), 10)
    .await
    .unwrap_err();
  assert!(
    error.to_string().contains("Timed out after 10ms"),
    "{error}"
  );
  assert!(client.shared.pending.lock().unwrap().is_empty());
  release_tx.send(()).unwrap();
  worker.await.unwrap();
  client.close();
  supervisor.await.unwrap();
}

/// A `/switch` replaces the direct link, and on a loaded box the replaced
/// worker's socket reaches EOF only after the new link already carries a
/// request. The replaced link's close-time sweep fails only its own
/// requests: the live link's in-flight request resolves from its own
/// worker instead of failing as "the session connection closed".
#[tokio::test]
async fn a_replaced_link_closing_late_never_fails_the_live_links_requests() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = UnixListener::bind(&socket).unwrap();
  tokio::spawn(spawn_mock_daemon(listener));
  let (client, _events) = DaemonClient::connect(&socket).await.unwrap();
  let ticket = |socket: &Path, session: &str| eukhe_types::daemon::DaemonPeerTransportTicket {
    purpose: "session_client".to_string(),
    socket_path: socket.to_string_lossy().to_string(),
    socket_identity: eukhe_types::platform::socket_identity(socket).unwrap(),
    worker_instance_id: "inst-1".to_string(),
    active_session_id: session.to_string(),
    grant_id: format!("grant-{session}"),
    token: "t".to_string(),
    expires_at: "2999-01-01T00:00:00.000Z".to_string(),
  };

  // The switched-away session's link, still open.
  let replaced_socket = dir.path().join("replaced.sock");
  let replaced_listener = UnixListener::bind(&replaced_socket).unwrap();
  tokio::spawn(spawn_mock_worker(replaced_listener));
  let (replaced_tx, mut replaced_events) = mpsc::unbounded_channel();
  let replaced = connect_direct(
    ticket(&replaced_socket, "s1"),
    Arc::clone(&client.shared),
    replaced_tx,
  )
  .await
  .unwrap();

  // The switched-to session's link serves the client; its worker holds
  // the answer until the replaced link's sweep has run.
  let live_socket = dir.path().join("live.sock");
  let live_listener = UnixListener::bind(&live_socket).unwrap();
  let (received_tx, received_rx) = oneshot::channel();
  let (release_tx, release_rx) = oneshot::channel();
  tokio::spawn(spawn_held_worker(live_listener, received_tx, release_rx));
  let live = connect_direct(
    ticket(&live_socket, "s2"),
    Arc::clone(&client.shared),
    client.direct.event_sender().unwrap(),
  )
  .await
  .unwrap();
  client.direct.set_link(Some(live));
  let request = tokio::spawn({
    let client = client.clone();
    async move {
      client
        .request_ok(DaemonCommand::GetState {
          id: None,
          active_session_id: "s2".to_string(),
          rest: Map::default(),
        })
        .await
    }
  });
  received_rx.await.unwrap();

  // The replaced worker's socket closes. Dropped without the switch's
  // close mark, its reader reports the loss right after its sweep: the
  // observable point the sweep is done.
  let replaced = Arc::new(replaced);
  // A stale request's failed-send fallback must not close the new link.
  client.direct.drop_link(&replaced);
  drop(replaced);
  let lost = tokio::time::timeout(Duration::from_secs(5), replaced_events.recv())
    .await
    .unwrap()
    .unwrap();
  assert!(
    matches!(
        &lost,
        DaemonClientEvent::DirectLinkLost { active_session_id } if active_session_id == "s1"
    ),
    "unexpected event: {lost:?}"
  );
  release_tx.send(()).unwrap();
  assert_eq!(request.await.unwrap().unwrap(), json!({ "id": "s2" }));
  client.close();
}

#[tokio::test]
async fn dead_connection_fails_pending_requests_immediately() {
  // The supervisor dies after the handshake while a request is in
  // flight: the reader task must fail the pending request at once
  // (the exit-hang class: the abort was accepted, but the client
  // then waited out the full request timeout on a dead socket).
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = UnixListener::bind(&socket).unwrap();
  let handle = tokio::spawn(async move {
    let writer = greet(&listener).await;
    // Hold the accept open until the request is in flight, then
    // close the socket (the supervisor process dies).
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(writer);
  });
  let (client, _events) = DaemonClient::connect(&socket).await.unwrap();
  // The default timeout is 30s; the failure must land in well under a
  // second because the socket died, not because a timer fired.
  let started = std::time::Instant::now();
  let error = client.request_ok(list_command()).await.unwrap_err();
  assert!(started.elapsed() < Duration::from_secs(1));
  assert!(
    error.to_string().contains("the daemon connection closed"),
    "unexpected error: {error}"
  );
  // The dead-connection failure is transport, never a daemon
  // refusal: the interactive loop must still exit on it.
  assert!(!is_daemon_rejection(&error));
  client.close();
  let _ = handle.await;
}

#[tokio::test]
async fn without_capability_upgrade_is_a_no_op() {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("d.sock");
  let listener = tokio::net::UnixListener::bind(&socket).unwrap();
  tokio::spawn(async move { spawn_mock_daemon(listener).await });
  let (client, _events) = DaemonClient::connect(&socket).await.unwrap();
  assert!(!client.supports_server_capability(DIRECT_PEER_TRANSPORT_CAPABILITY));
  assert!(!client.upgrade_direct("s1").await.unwrap());
  assert_eq!(client.direct_session_id(), None);
  client.close();
}

/// The launcher's view of a greeting: the daemon's build is its
/// `appVersion` and `runtime.buildId`, and it relates to this build by its
/// id, else by the rank of its version; a hello without a build id and
/// without another version has nothing to compare and reads as this build.
/// Another protocol name or a non-JSON first line is a typed foreign
/// holder — never a plain connect failure the launcher would read as
/// "nothing listening".
#[tokio::test]
async fn greetings_classify_daemon_builds_and_foreign_daemons() {
  use crate::daemon_build::{relation, Build, Relation};
  const VERSION: &str = eukhe_build_info::VERSION;
  let pre_identity_build_id = format!("eukhe-daemon-rs-{VERSION}");
  // A build compiled without a known commit reports the bare version
  // itself: then the pre-identity daemon is indistinguishable from it.
  let pre_identity_outcome = if pre_identity_build_id == eukhe_build_info::DAEMON_BUILD_ID {
    Relation::Same
  } else {
    Relation::Other
  };
  let hello = |extra: Value| {
    let mut hello = json!({
        "type": "daemon_hello",
        "protocol": { "name": "eukhe.daemon", "version": 7 },
    });
    if let (Some(hello), Some(extra)) = (hello.as_object_mut(), extra.as_object()) {
      hello.extend(extra.clone());
    }
    hello.to_string()
  };
  let cases = [
    hello(json!({ "appVersion": VERSION })),
    hello(json!({ "appVersion": "0.0.1-old" })),
    hello(json!({ "runtime": { "buildId": "eukhe-daemon-rs-0.0.1-old" } })),
    hello(json!({
        "appVersion": VERSION,
        "runtime": { "buildId": eukhe_build_info::DAEMON_BUILD_ID },
    })),
    hello(json!({
        "appVersion": VERSION,
        "runtime": { "buildId": format!("eukhe-daemon-rs-{VERSION}+d1ca7bf22000") },
    })),
    hello(json!({
        "appVersion": VERSION,
        "runtime": { "buildId": pre_identity_build_id },
    })),
    hello(json!({})),
    json!({
        "type": "daemon_hello",
        "protocol": { "name": "eukhe-old.daemon", "version": 7 },
        "appVersion": "0.9.9-eukhe.1",
    })
    .to_string(),
    "HTTP/1.1 400 Bad Request".to_string(),
  ];
  let dir = tempfile::TempDir::new().unwrap();
  let mut outcomes = Vec::new();
  for (index, greeting) in cases.into_iter().enumerate() {
    let socket = dir.path().join(format!("d{index}.sock"));
    let listener = UnixListener::bind(&socket).unwrap();
    let server = tokio::spawn(async move {
      let (stream, _) = listener.accept().await.expect("accept");
      let (reader, mut writer) = stream.into_split();
      writer
        .write_all(format!("{greeting}\n").as_bytes())
        .await
        .unwrap();
      // Hold the connection until the client hangs up.
      let mut line = String::new();
      let _ = BufReader::new(reader).read_line(&mut line).await;
    });
    let outcome = match DaemonClient::connect(&socket).await {
      Ok((client, _events)) => {
        let outcome = relation(Build::THIS, client.daemon_build());
        client.close();
        Ok(outcome)
      }
      Err(error) => Err((
        is_foreign_daemon(&error),
        error
          .to_string()
          .replace(&socket.display().to_string(), "<socket>"),
      )),
    };
    outcomes.push(outcome);
    server.abort();
  }
  assert_eq!(
    outcomes,
    vec![
      Ok(Relation::Same),
      Ok(Relation::Older),
      Ok(Relation::Older),
      Ok(Relation::Same),
      Ok(Relation::Other),
      Ok(pre_identity_outcome),
      Ok(Relation::Same),
      Err((
        true,
        "the daemon on <socket> speaks an unknown protocol \"eukhe-old.daemon\"".to_string()
      )),
      Err((
        true,
        "the daemon on <socket> sent an unparseable handshake: HTTP/1.1 400 Bad Request"
          .to_string()
      )),
    ]
  );
}
