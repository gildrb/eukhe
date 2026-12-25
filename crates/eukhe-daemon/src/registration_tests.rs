use super::*;
use crate::protocol::{DAEMON_PROTOCOL_NAME, DAEMON_PROTOCOL_VERSION};
use eukhe_types::platform::transport::{bind_transport, TransportStream};

/// Only the supervisor's unknown-worker verdict is definitive: the
/// transient failures (a shutting-down supervisor, an unreachable
/// socket, a timed-out response) stay retryable, and the loop's own
/// "registration rejected" wrap still exposes the verdict inside it.
#[test]
fn only_the_unknown_worker_verdict_is_definitive() {
  assert!(is_definitive_rejection(
    "registration rejected: Unknown session worker: abc123def456"
  ));
  assert!(is_definitive_rejection("Unknown session worker: w"));
  assert!(!is_definitive_rejection(
    "registration rejected: Supervisor is shutting down"
  ));
  assert!(!is_definitive_rejection(
    "registration rejected: Session worker authentication failed"
  ));
  assert!(!is_definitive_rejection("registration connect timed out"));
  assert!(!is_definitive_rejection("read daemon hello"));
}

fn test_config(dir: &std::path::Path, supervisor_socket: &std::path::Path) -> WorkerConfig {
  WorkerConfig {
    socket_path: dir.join("worker.sock"),
    supervisor_socket_path: supervisor_socket.to_path_buf(),
    token: "bootstrap-token".to_string(),
    worker_instance_id: "instance-1".to_string(),
    active_session_id: "abc123def456".to_string(),
    agent_dir: dir.to_path_buf(),
    recovery_journal_path: dir.join("recovery.jsonl"),
    script: None,
  }
}

/// Fake supervisor connection: write hello, read the registration
/// envelope, respond success, and return the parsed command.
async fn fake_supervisor_handshake(
  stream: Box<dyn TransportStream>,
) -> anyhow::Result<(
  Value,
  BufReader<Box<dyn AsyncReadHalf>>,
  Box<dyn AsyncWriteHalf>,
)> {
  let stream: Box<dyn TransportStream> = stream;
  let (read_half, mut write_half) = stream.split();
  let mut reader = BufReader::new(read_half);
  write_half
    .write_all(
      b"{\"type\":\"daemon_hello\",\"protocol\":{\"name\":\"eukhe.daemon\",\"version\":7}}\n",
    )
    .await?;
  write_half.flush().await?;
  let mut line = String::new();
  reader.read_line(&mut line).await?;
  let envelope: Value = serde_json::from_str(line.trim())?;
  assert_eq!(
    envelope["protocol"],
    json!({"name": DAEMON_PROTOCOL_NAME, "version": DAEMON_PROTOCOL_VERSION})
  );
  let request_id = envelope["id"].as_str().unwrap_or_default().to_string();
  let response = json!({
      "id": request_id,
      "type": "response",
      "command": "worker_register",
      "success": true,
  });
  write_half
    .write_all(format!("{response}\n").as_bytes())
    .await?;
  write_half.flush().await?;
  Ok((envelope["command"].clone(), reader, write_half))
}

#[tokio::test]
async fn worker_registers_then_re_registers_with_same_identity() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor_socket = dir.path().join("supervisor.sock");
  // No listener yet: the first attempts must fail and retry with
  // backoff until the supervisor appears.
  let config = test_config(dir.path(), &supervisor_socket);
  let handle = start(&config).expect("registration starts");

  // Let at least one failed attempt land (backoff path coverage).
  tokio::time::sleep(Duration::from_millis(300)).await;

  let listener = bind_transport(&supervisor_socket, eukhe_bend::rules::fsmode::peer_verdict)
    .await
    .expect("bind");
  // First registration: full identity, no session id yet.
  let stream = tokio::time::timeout(Duration::from_secs(5), listener.accept())
    .await
    .expect("registration within bounded window")
    .expect("accept");
  let (command, mut reader, mut fake_writer) =
    fake_supervisor_handshake(stream).await.expect("handshake");
  assert_eq!(command["type"], "worker_register");
  assert_eq!(command["activeSessionId"], "abc123def456");
  assert_eq!(
    command["socketPath"],
    dir.path().join("worker.sock").to_string_lossy().to_string()
  );
  assert_eq!(command["workerInstanceId"], "instance-1");
  assert_eq!(command["token"], "bootstrap-token");
  assert!(command["sessionId"].is_null());
  assert!(command["pid"].as_u64().unwrap_or_default() > 0);

  // The session is created while connected: re-register in place with
  // the persisted session id on the same connection.
  handle.notify_session_created("session-uuid-1".to_string());
  let mut line = String::new();
  tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line))
    .await
    .expect("re-registration within bounded window")
    .expect("read re-register");
  let envelope: Value = serde_json::from_str(line.trim()).expect("parse re-register");
  assert_eq!(envelope["command"]["sessionId"], "session-uuid-1");
  let request_id = envelope["id"].as_str().unwrap_or_default().to_string();
  let response = json!({
      "id": request_id,
      "type": "response",
      "command": "worker_register",
      "success": true,
  });
  fake_writer
    .write_all(format!("{response}\n").as_bytes())
    .await
    .expect("respond");
  fake_writer.flush().await.expect("flush");

  // Supervisor dies: the worker must re-register with the SAME
  // identity (plus the session id) within a bounded window.
  drop(reader);
  drop(fake_writer);
  let stream2 = tokio::time::timeout(Duration::from_secs(10), listener.accept())
    .await
    .expect("re-registration after supervisor restart")
    .expect("accept");
  let (command2, reader2, writer2) = fake_supervisor_handshake(stream2)
    .await
    .expect("handshake 2");
  assert_eq!(command2["activeSessionId"], "abc123def456");
  assert_eq!(command2["token"], "bootstrap-token");
  assert_eq!(
    command2["socketPath"],
    dir.path().join("worker.sock").to_string_lossy().to_string()
  );
  assert_eq!(command2["workerInstanceId"], "instance-1");
  assert_eq!(command2["sessionId"], "session-uuid-1");
  drop(reader2);
  drop(writer2);
}

/// A definitive rejection on the HELD connection retires too: the
/// in-place `SessionCreated` re-registration can carry the unknown-
/// worker verdict (the supervisor lost this identity between the
/// initial registration and the session's creation), and the terminal
/// handling does not depend on which attempt the refusal rides —
/// retiring there as well keeps the refused worker from retrying
/// forever against a supervisor that will never adopt it.
#[tokio::test]
async fn a_definitive_rejection_on_the_held_connection_retires() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor_socket = dir.path().join("supervisor.sock");
  let config = test_config(dir.path(), &supervisor_socket);
  let handle = start(&config).expect("registration starts");

  let listener = bind_transport(&supervisor_socket, eukhe_bend::rules::fsmode::peer_verdict)
    .await
    .expect("bind");
  let stream = tokio::time::timeout(Duration::from_secs(5), listener.accept())
    .await
    .expect("registration within bounded window")
    .expect("accept");
  let (command, mut reader, mut fake_writer) =
    fake_supervisor_handshake(stream).await.expect("handshake");
  assert_eq!(command["type"], "worker_register");

  // The session is created while connected: the in-place
  // re-registration is refused for good.
  handle.notify_session_created("session-uuid-1".to_string());
  let mut line = String::new();
  tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line))
    .await
    .expect("re-registration within bounded window")
    .expect("read re-register");
  let envelope: Value = serde_json::from_str(line.trim()).expect("parse re-register");
  let request_id = envelope["id"].as_str().unwrap_or_default().to_string();
  let response = json!({
      "id": request_id,
      "type": "response",
      "command": "worker_register",
      "success": false,
      "error": "Unknown session worker: abc123def456",
  });
  fake_writer
    .write_all(
      format!(
        "{response}
"
      )
      .as_bytes(),
    )
    .await
    .expect("refuse");
  fake_writer.flush().await.expect("flush");
  tokio::time::timeout(Duration::from_secs(5), handle.retired())
    .await
    .expect("the definitive rejection on the held connection retires the worker");
  // No further registration attempt: the loop ended.
  tokio::time::sleep(Duration::from_millis(750)).await;
  let late = tokio::time::timeout(Duration::from_millis(750), listener.accept()).await;
  assert!(late.is_err(), "a retired registration never retries");
}

/// The definitive rejection retires the worker: a supervisor that
/// answers `worker_register` with the unknown-worker error ends the
/// retry loop (the `retired` signal resolves) and no further
/// registration arrives — a transient rejection (a shutting-down
/// supervisor) keeps the loop retrying instead.
#[tokio::test]
async fn a_tombstoned_registration_refusal_retires_the_worker() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor_socket = dir.path().join("supervisor.sock");
  let config = test_config(dir.path(), &supervisor_socket);
  let listener = bind_transport(&supervisor_socket, eukhe_bend::rules::fsmode::peer_verdict)
    .await
    .expect("bind");
  let handle = start(&config).expect("registration starts");

  let refusal = tombstoned_registration_refusal("abc123def456");
  let started = std::time::Instant::now();
  let attempts = Arc::new(std::sync::Mutex::new(Vec::<u128>::new()));
  let refuser = {
    let attempts = Arc::clone(&attempts);
    tokio::spawn(async move {
      loop {
        let Ok(stream) = listener.accept().await else {
          return;
        };
        let (read_half, mut write_half) = stream.split();
        let mut reader = BufReader::new(read_half);
        write_half
          .write_all(
            b"{\"type\":\"daemon_hello\",\"protocol\":{\"name\":\"eukhe.daemon\",\"version\":7}}\n",
          )
          .await
          .expect("hello");
        let mut line = String::new();
        reader.read_line(&mut line).await.expect("register");
        let envelope: Value = serde_json::from_str(line.trim()).expect("envelope");
        let request_id = envelope["id"].as_str().unwrap_or_default().to_string();
        let response = json!({
            "id": request_id,
            "type": "response",
            "command": "worker_register",
            "success": false,
            "error": refusal,
        });
        attempts.lock().unwrap().push(started.elapsed().as_millis());
        write_half
          .write_all(format!("{response}\n").as_bytes())
          .await
          .expect("refuse");
        write_half.flush().await.expect("flush");
      }
    })
  };

  tokio::time::timeout(Duration::from_secs(6), handle.retired())
    .await
    .unwrap_or_else(|_| {
      let attempts = attempts.lock().unwrap();
      panic!(
        "the tombstoned refusal never retired the worker: {} re-registrations within 6s: {:?}",
        attempts.len(),
        *attempts
      );
    });

  let attempts = attempts.lock().unwrap();
  assert_eq!(attempts.len(), 1, "a retired registration never retries");
  refuser.abort();
}

#[tokio::test]
async fn a_definitive_rejection_retires_and_a_transient_one_retries() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor_socket = dir.path().join("supervisor.sock");
  let config = test_config(dir.path(), &supervisor_socket);
  let handle = start(&config).expect("registration starts");
  let listener = bind_transport(&supervisor_socket, eukhe_bend::rules::fsmode::peer_verdict)
    .await
    .expect("bind");

  // The supervisor refuses the identity for good: the loop must
  // resolve the retirement signal and stop registering.
  let stream = tokio::time::timeout(Duration::from_secs(5), listener.accept())
    .await
    .expect("first registration within bounded window")
    .expect("accept");
  let (reader, mut writer) = stream.split();
  let mut reader = BufReader::new(reader);
  writer
    .write_all(
      b"{\"type\":\"daemon_hello\",\"protocol\":{\"name\":\"eukhe.daemon\",\"version\":7}}\n",
    )
    .await
    .expect("hello");
  let mut line = String::new();
  reader.read_line(&mut line).await.expect("register");
  let envelope: Value = serde_json::from_str(line.trim()).expect("envelope");
  let request_id = envelope["id"].as_str().unwrap_or_default().to_string();
  let response = json!({
      "id": request_id,
      "type": "response",
      "command": "worker_register",
      "success": false,
      "error": "Unknown session worker: abc123def456",
  });
  writer
    .write_all(format!("{response}\n").as_bytes())
    .await
    .expect("refuse");
  tokio::time::timeout(Duration::from_secs(5), handle.retired())
    .await
    .expect("the definitive rejection retires the worker");
  // No further registration attempt: the loop ended.
  tokio::time::sleep(Duration::from_millis(750)).await;
  let late = tokio::time::timeout(Duration::from_millis(750), listener.accept()).await;
  assert!(late.is_err(), "a retired registration never retries");

  // A transient refusal keeps the loop alive: the next attempt
  // arrives within the backoff cadence.
  let config = test_config(dir.path(), &supervisor_socket);
  let handle = start(&config).expect("registration starts");
  let stream = tokio::time::timeout(Duration::from_secs(5), listener.accept())
    .await
    .expect("transient registration within bounded window")
    .expect("accept");
  let (reader, mut writer) = stream.split();
  let mut reader = BufReader::new(reader);
  writer
    .write_all(
      b"{\"type\":\"daemon_hello\",\"protocol\":{\"name\":\"eukhe.daemon\",\"version\":7}}\n",
    )
    .await
    .expect("hello");
  let mut line = String::new();
  reader.read_line(&mut line).await.expect("register");
  let envelope: Value = serde_json::from_str(line.trim()).expect("envelope");
  let request_id = envelope["id"].as_str().unwrap_or_default().to_string();
  let response = json!({
      "id": request_id,
      "type": "response",
      "command": "worker_register",
      "success": false,
      "error": "Supervisor is shutting down",
  });
  writer
    .write_all(format!("{response}\n").as_bytes())
    .await
    .expect("refuse");
  let retry = tokio::time::timeout(Duration::from_secs(10), listener.accept())
    .await
    .expect("a transient refusal retries")
    .expect("accept");
  drop(retry);
  drop(handle);
}
