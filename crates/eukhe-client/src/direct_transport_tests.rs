use super::*;

fn ticket_json(expires_at: &str) -> (serde_json::Value, tempfile::TempDir) {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("worker.sock");
  // A real socket file so the identity check has something to stat.
  std::os::unix::net::UnixListener::bind(&socket).unwrap();
  let identity = eukhe_types::platform::socket_identity(&socket).unwrap();
  let ticket = json!({
      "purpose": "session_client",
      "socketPath": socket.to_string_lossy(),
      "socketIdentity": { "dev": identity.dev, "ino": identity.ino },
      "workerInstanceId": "inst-1",
      "activeSessionId": "abc123",
      "grantId": "g1",
      "token": "t",
      "expiresAt": expires_at,
  });
  (ticket, dir)
}

/// Minimal scripted worker used by the link tests: hello, one
/// `peer_auth` response, then the process dies (the socket tears down
/// the way a `SIGKILLed` worker does).
async fn spawn_mock_worker(listener: tokio::net::UnixListener) {
  let (stream, _) = listener.accept().await.expect("accept");
  let (reader, mut writer) = stream.into_split();
  let mut reader = framing::PrivateFrameReader::new(reader, framing::DEFAULT_PRIVATE_FRAME_LIMITS);
  let hello = framing::encode_private_frame(
    &json!({ "kind": "outbound", "outboundType": "daemon_hello" }),
    &serde_json::to_vec(&json!({ "type": "daemon_hello" })).unwrap(),
    framing::DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .unwrap();
  writer.write_all(&hello).await.unwrap();
  writer.flush().await.unwrap();
  let Some(frame) = reader.read_frame().await.unwrap() else {
    return;
  };
  let request_id = frame
    .header
    .get("requestId")
    .and_then(Value::as_str)
    .unwrap()
    .to_string();
  let response = json!({
      "type": "response",
      "id": request_id,
      "command": "peer_auth",
      "success": true,
      "data": {
          "workerInstanceId": "inst-1",
          "activeSessionId": "abc123",
          "purpose": "session_client",
      },
  });
  let frame = framing::encode_private_frame(
    &json!({ "kind": "outbound", "outboundType": "response", "requestId": request_id }),
    &serde_json::to_vec(&response).unwrap(),
    framing::DEFAULT_PRIVATE_FRAME_LIMITS,
  )
  .unwrap();
  writer.write_all(&frame).await.unwrap();
  writer.flush().await.unwrap();
  // The worker process dies.
  drop(writer);
}

async fn live_link_and_channel() -> (
  DirectLink,
  mpsc::UnboundedReceiver<DaemonClientEvent>,
  tempfile::TempDir,
) {
  let dir = tempfile::TempDir::new().unwrap();
  let socket = dir.path().join("worker.sock");
  let listener = tokio::net::UnixListener::bind(&socket).unwrap();
  let identity = eukhe_types::platform::socket_identity(&socket).unwrap();
  let ticket = DaemonPeerTransportTicket {
    purpose: "session_client".to_string(),
    socket_path: socket.to_string_lossy().to_string(),
    socket_identity: identity,
    worker_instance_id: "inst-1".to_string(),
    active_session_id: "abc123".to_string(),
    grant_id: "g1".to_string(),
    token: "t".to_string(),
    expires_at: "2999-01-01T00:00:00.000Z".to_string(),
  };
  tokio::spawn(async move { spawn_mock_worker(listener).await });
  let shared = Arc::new(crate::daemon_client::Shared::default());
  let (event_tx, event_rx) = mpsc::unbounded_channel();
  let link = connect_direct(ticket, shared, event_tx)
    .await
    .expect("direct link");
  (link, event_rx, dir)
}

#[tokio::test]
async fn worker_death_emits_direct_link_lost() {
  let (link, mut events, _dir) = live_link_and_channel().await;
  assert!(link.is_alive());
  // The worker socket tears down; the reader pump must report the
  // lost session so the UI arms its re-attach loop.
  let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
    .await
    .unwrap()
    .unwrap();
  assert!(
    matches!(
        &event,
        DaemonClientEvent::DirectLinkLost {
            active_session_id
        } if active_session_id == "abc123"
    ),
    "unexpected event: {event:?}"
  );
}

#[tokio::test]
async fn intentional_close_does_not_emit_direct_link_lost() {
  let (link, mut events, _dir) = live_link_and_channel().await;
  // A session switch marks the link dead before its EOF arrives;
  // the pump must not arm a re-attach for an intentional close.
  link.close();
  let event = tokio::time::timeout(Duration::from_millis(300), events.recv()).await;
  // The worker's EOF still ends the pump (the channel closes), but no
  // `DirectLinkLost` may ride it for an intentionally closed link.
  assert!(
    !matches!(event, Ok(Some(DaemonClientEvent::DirectLinkLost { .. }))),
    "intentional close must not emit DirectLinkLost: {event:?}"
  );
}

#[test]
fn ticket_shape_gates() {
  const FRESH: &str = "2999-01-01T00:00:00.000Z";
  const STALE: &str = "2000-01-01T00:00:00.000Z";
  let (value, _dir) = ticket_json(FRESH);
  let ticket = read_session_transport_ticket(&value, "abc123").expect("valid ticket");
  assert_eq!(ticket.grant_id, "g1");

  // Wrong session target.
  assert!(read_session_transport_ticket(&value, "other").is_err());
  // A pre-epoch time must not wrap, nor an invalid day roll into March.
  let mut expired = value;
  for expiry in [
    STALE,
    "1969-12-31T23:59:59.999Z",
    "2999-02-29T00:00:00Z",
    "2999-01-01T00x00x00Z",
    "2999-01-01 00:00:00Z",
  ] {
    expired["expiresAt"] = json!(expiry);
    assert_eq!(
      read_session_transport_ticket(&expired, "abc123")
        .err()
        .map(|error| error.to_string())
        .as_deref(),
      Some("direct transport ticket expired"),
      "{expiry}"
    );
  }
  // Wrong socket identity (a different file).
  let (mut moved, _d3) = ticket_json(FRESH);
  moved["socketIdentity"]["ino"] = json!(1);
  assert!(read_session_transport_ticket(&moved, "abc123").is_err());
  // Missing fields.
  let (mut missing, _d4) = ticket_json(FRESH);
  missing["token"] = json!("");
  assert!(read_session_transport_ticket(&missing, "abc123").is_err());
}

#[test]
fn iso_parse_covers_ticket_expiry() {
  assert_eq!(iso_to_unix_ms("1970-01-01T00:00:00.000Z"), Some(0));
  assert_eq!(iso_to_unix_ms("1970-01-01T00:00:01Z"), Some(1_000));
  assert_eq!(iso_to_unix_ms("garbage"), None);
  assert_eq!(iso_to_unix_ms("2024-13-01T00:00:00Z"), None);
}
