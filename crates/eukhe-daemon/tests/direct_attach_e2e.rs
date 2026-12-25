#![allow(clippy::large_futures)]
#![allow(
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
// The fn-length threshold is a style gate, not correctness; the structure
// campaign owns the god-fn splits as a follow-up.
#![allow(clippy::too_many_lines)]
// API-shape opinions, not defects; the surfaces are deliberate.
#![allow(
  clippy::unnecessary_wraps,
  clippy::zero_sized_map_values,
  clippy::struct_excessive_bools,
  clippy::struct_field_names
)]
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "support/supervisor.rs"]
mod supervisor;
use supervisor::spawn_listening as spawn_supervisor;

#[path = "support/command_client.rs"]
mod command_client;
type Client = command_client::Client<20, 20>;

#[path = "support/worker_frames.rs"]
mod worker_frames;
type WorkerClient = worker_frames::WorkerClient<10>;

impl WorkerClient {
  fn connect(socket: &Path) -> (Self, Value) {
    let stream =
      eukhe_types::platform::transport::connect_std(socket).expect("connect worker socket");
    stream
      .set_read_timeout(Some(Duration::from_millis(100)))
      .expect("set timeout");
    let mut client = WorkerClient { stream };
    let (header, payload) = client.read_frame();
    assert_eq!(header["outboundType"], "daemon_hello", "worker hello");
    let hello: Value = serde_json::from_slice(&payload).expect("hello payload");
    (client, hello)
  }

  fn request(&mut self, command_type: &str, payload: &Value) -> Value {
    static NEXT_REQUEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let request_id = format!(
      "req-{}",
      NEXT_REQUEST.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    );
    self.send_frame(
      &json!({
          "kind": "command",
          "requestId": request_id,
          "commandType": command_type,
      }),
      payload,
    );
    loop {
      let (header, body) = self.read_frame();
      if header["outboundType"].as_str() == Some("response")
        && header["requestId"].as_str() == Some(request_id.as_str())
      {
        let mut value: Value = serde_json::from_slice(&body).expect("response body");
        value["id"] = json!(request_id);
        return value;
      }
    }
  }

  fn next_event(&mut self, timeout: Duration) -> Option<Value> {
    let deadline = Instant::now() + timeout;
    loop {
      assert!(Instant::now() < deadline, "timed out waiting for an event");
      let (header, body) = self.read_frame();
      if header["outboundType"].as_str() == Some("session_event") {
        return Some(serde_json::from_slice(&body).expect("event payload"));
      }
    }
  }
}

struct WorkerIdentity {
  socket_path: PathBuf,
  worker_instance_id: String,
}

fn load_worker_identity(agent_dir: &Path, socket: &Path, worker_id: &str) -> WorkerIdentity {
  let descriptor_dir = eukhe_daemon::descriptor::descriptor_dir(agent_dir, socket);
  let content = std::fs::read_to_string(descriptor_dir.join(format!("{worker_id}.json")))
    .expect("descriptor file");
  let value: Value = serde_json::from_str(&content).expect("descriptor json");
  WorkerIdentity {
    socket_path: PathBuf::from(value["socketPath"].as_str().expect("socket path")),
    worker_instance_id: value["workerInstanceId"]
      .as_str()
      .expect("worker instance id")
      .to_string(),
  }
}

fn get_ticket(client: &mut Client, session_id: &str) -> Value {
  client.send_command(
    "ticket",
    &json!({ "type": "get_direct_worker_transport", "activeSessionId": session_id }),
  );
  let response = client.read_response("ticket");
  assert_eq!(
    response["success"], true,
    "ticket request failed: {response}"
  );
  response["data"].clone()
}

fn peer_auth(worker: &mut WorkerClient, ticket: &Value) -> Value {
  worker.request(
    "peer_auth",
    &json!({
        "type": "peer_auth",
        "grantId": ticket["grantId"],
        "token": ticket["token"],
        "workerInstanceId": ticket["workerInstanceId"],
        "purpose": "session_client",
    }),
  )
}

#[test]
fn direct_attach_ticket_streams_across_supervisor_kill9() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let agent_dir = dir.path().join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).expect("sessions dir");

  let script_path = dir.path().join("script.json");
  std::fs::write(
    &script_path,
    json!({ "responses": [
            { "text": "turn-1", "delayMs": 1500 },
            { "text": "turn-2", "delayMs": 10 },
        ] })
    .to_string(),
  )
  .expect("write script");

  let mut daemon = spawn_supervisor(&socket, &agent_dir);
  let (mut client, hello) = Client::connect(&socket);
  assert_eq!(hello["type"], "daemon_hello");
  assert!(
    hello["serverCapabilities"]
      .as_array()
      .expect("capabilities")
      .iter()
      .any(|capability| capability == "direct_peer_transport"),
    "supervisor advertises direct peer transport"
  );

  client.send_command(
    "create",
    &json!({
        "type": "create",
        "config": {
            "cwd": dir.path().to_string_lossy(),
            "sessionDir": sessions_dir.to_string_lossy(),
            "script": script_path.to_string_lossy(),
        },
    }),
  );
  let created = client.read_response("create");
  assert_eq!(created["success"], true, "create failed: {created}");
  let session_id = created["data"]["id"]
    .as_str()
    .or_else(|| created["data"]["sessionId"].as_str())
    .expect("session id")
    .to_string();
  let identity = load_worker_identity(&agent_dir, &socket, &session_id);

  let ticket = get_ticket(&mut client, &session_id);
  assert_eq!(ticket["purpose"], "session_client");
  assert_eq!(ticket["activeSessionId"], session_id);
  assert_eq!(ticket["workerInstanceId"], identity.worker_instance_id);
  assert_eq!(
    ticket["socketPath"].as_str().expect("socket path"),
    identity.socket_path.to_string_lossy().to_string()
  );
  let expires = eukhe_daemon::util::iso_to_unix_ms(ticket["expiresAt"].as_str().expect("expiry"))
    .expect("expiry is ISO");
  let now = eukhe_daemon::util::now_ms();
  assert!(
    expires > now && expires <= now + 10_000,
    "ticket TTL is the TS 10s window"
  );

  let (mut worker, _hello) = WorkerClient::connect(&identity.socket_path);
  let auth = peer_auth(&mut worker, &ticket);
  assert_eq!(auth["success"], true, "peer auth failed: {auth}");
  assert_eq!(auth["data"]["activeSessionId"], session_id);
  assert_eq!(
    auth["data"]["workerInstanceId"],
    identity.worker_instance_id
  );

  let (mut replay, _hello2) = WorkerClient::connect(&identity.socket_path);
  let replay_auth = peer_auth(&mut replay, &ticket);
  assert_eq!(
    replay_auth["success"], false,
    "grants are single use: {replay_auth}"
  );
  assert_eq!(
    replay_auth["error"], "Peer authentication failed",
    "TS auth failure string"
  );
  replay.stream.shutdown(std::net::Shutdown::Both).ok();

  let attach = worker.request(
    "attach",
    &json!({
        "type": "attach",
        "activeSessionId": session_id,
        "clientId": "e2e-direct-client",
        "capabilities": ["attach_snapshot", "event_sequence", "slim_attach"],
    }),
  );
  assert_eq!(attach["success"], true, "direct attach failed: {attach}");
  assert_eq!(attach["data"]["activeSessionId"], session_id);
  assert!(attach["data"]["snapshot"].is_object(), "snapshot present");

  let denied = worker.request("list", &json!({ "type": "list" }));
  assert_eq!(
    denied["success"], false,
    "list must not run on the direct peer transport: {denied}"
  );
  assert_eq!(
    denied["error"], "Command is not allowed on this direct peer transport",
    "TS gate string"
  );

  let prompt = worker.request(
    "prompt",
    &json!({
        "type": "prompt",
        "activeSessionId": session_id,
        "message": "first turn",
    }),
  );
  assert_eq!(prompt["success"], true, "direct prompt failed: {prompt}");
  let mut saw_message_start = false;
  let event = loop {
    let event = worker
      .next_event(Duration::from_secs(10))
      .expect("event on the direct socket");
    match event["event"]["type"].as_str() {
      Some("message_start") if !saw_message_start => {
        saw_message_start = true;
        daemon.child.kill().expect("kill -9 supervisor");
        let _ = daemon.child.wait();
      }
      Some("message_end") if event["event"]["message"]["role"] == "assistant" => {
        break event;
      }
      _ => {}
    }
  };
  assert!(saw_message_start, "the kill happened mid-stream");
  assert_eq!(
    event["event"]["message"]["content"],
    json!([{ "type": "text", "text": "turn-1" }]),
    "the in-flight turn completed over the direct socket with the supervisor dead"
  );
  let mut saw_turn_end = false;
  while !saw_turn_end {
    let event = worker
      .next_event(Duration::from_secs(10))
      .expect("turn end after the kill");
    if event["event"]["type"] == "turn_end" {
      saw_turn_end = true;
    }
  }

  let mut daemon2 = spawn_supervisor(&socket, &agent_dir);
  let (mut client2, _hello) = Client::connect(&socket);
  let deadline = Instant::now() + Duration::from_secs(15);
  let roster = loop {
    client2.send_command("list", &json!({ "type": "list" }));
    let list = client2.read_response("list");
    assert!(Instant::now() < deadline, "roster never rebuilt: {list}");
    let sessions = list["data"]["sessions"]
      .as_array()
      .cloned()
      .unwrap_or_default();
    if sessions
      .iter()
      .any(|summary| summary["id"].as_str() == Some(session_id.as_str()))
    {
      break sessions;
    }
    std::thread::sleep(Duration::from_millis(100));
  };
  assert_eq!(roster.len(), 1, "roster rebuilt with the same session");

  let ticket2 = get_ticket(&mut client2, &session_id);
  assert_eq!(ticket2["activeSessionId"], session_id);
  assert_ne!(
    ticket2["grantId"], ticket["grantId"],
    "the new ticket carries a fresh grant"
  );
  let (mut worker2, _hello) = WorkerClient::connect(&identity.socket_path);
  let auth2 = peer_auth(&mut worker2, &ticket2);
  assert_eq!(auth2["success"], true, "fresh ticket admitted: {auth2}");
  let attach2 = worker2.request(
    "attach",
    &json!({
        "type": "attach",
        "activeSessionId": session_id,
        "clientId": "e2e-direct-client-2",
        "capabilities": ["attach_snapshot", "event_sequence", "slim_attach"],
    }),
  );
  assert_eq!(attach2["success"], true, "reattach failed: {attach2}");
  assert_eq!(
    attach2["data"]["snapshot"]["messages"]
      .as_array()
      .map(Vec::len),
    Some(2),
    "the snapshot carries the persisted first turn: {attach2}"
  );

  let prompt2 = worker2.request(
    "prompt",
    &json!({
        "type": "prompt_and_wait",
        "activeSessionId": session_id,
        "message": "second turn",
    }),
  );
  assert_eq!(prompt2["success"], true, "second prompt failed: {prompt2}");
  let answer = loop {
    let event = worker2
      .next_event(Duration::from_secs(10))
      .expect("second turn event");
    if event["event"]["type"] == "message_end" && event["event"]["message"]["role"] == "assistant" {
      break event["event"]["message"]["content"].clone();
    }
  };
  assert_eq!(
    answer,
    json!([{ "type": "text", "text": "turn-2" }]),
    "second scripted turn completed"
  );

  client2.send_command("sd", &json!({ "type": "shutdown" }));
  let shutdown = client2.read_response("sd");
  assert_eq!(shutdown["success"], true, "shutdown failed: {shutdown}");
  let deadline = Instant::now() + Duration::from_secs(10);
  while daemon2.child.try_wait().expect("try wait").is_none() {
    assert!(Instant::now() < deadline, "restarted supervisor exited");
    std::thread::sleep(Duration::from_millis(50));
  }
}

#[test]
fn unused_ticket_expires() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let agent_dir = dir.path().join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).expect("sessions dir");
  let script_path = dir.path().join("script.json");
  std::fs::write(
    &script_path,
    json!({ "responses": [ { "text": "x", "delayMs": 10 } ] }).to_string(),
  )
  .expect("write script");

  let daemon = spawn_supervisor(&socket, &agent_dir);
  let (mut client, _hello) = Client::connect(&socket);
  client.send_command(
    "create",
    &json!({
        "type": "create",
        "config": {
            "cwd": dir.path().to_string_lossy(),
            "sessionDir": sessions_dir.to_string_lossy(),
            "script": script_path.to_string_lossy(),
        },
    }),
  );
  let created = client.read_response("create");
  assert_eq!(created["success"], true, "create failed: {created}");
  let session_id = created["data"]["id"]
    .as_str()
    .or_else(|| created["data"]["sessionId"].as_str())
    .expect("session id")
    .to_string();
  let identity = load_worker_identity(&agent_dir, &socket, &session_id);
  let _ = &daemon;

  let ticket = get_ticket(&mut client, &session_id);
  let expires = eukhe_daemon::util::iso_to_unix_ms(ticket["expiresAt"].as_str().expect("expiry"))
    .expect("expiry");
  let wait = expires.saturating_sub(eukhe_daemon::util::now_ms()) + 500;
  std::thread::sleep(Duration::from_millis(wait));

  let (mut worker, _hello) = WorkerClient::connect(&identity.socket_path);
  let auth = peer_auth(&mut worker, &ticket);
  assert_eq!(
    auth["success"], false,
    "an expired grant must not authenticate: {auth}"
  );

  let fresh = get_ticket(&mut client, &session_id);
  let (mut worker2, _hello) = WorkerClient::connect(&identity.socket_path);
  let auth_fresh = peer_auth(&mut worker2, &fresh);
  assert_eq!(
    auth_fresh["success"], true,
    "fresh grant works: {auth_fresh}"
  );

  client.send_command("sd", &json!({ "type": "shutdown" }));
  let shutdown = client.read_response("sd");
  assert_eq!(shutdown["success"], true, "shutdown failed: {shutdown}");
}
