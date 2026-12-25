use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "support/supervisor.rs"]
mod supervisor;
use supervisor::process::Daemon;
use supervisor::spawn_daemon;

#[path = "support/command_client.rs"]
mod command_client;
type Client = command_client::Client<15, 20, 5>;

#[path = "support/buffered_lines.rs"]
mod buffered_lines;

impl Client {
  fn wait_until_queued(&mut self, session_id: &str, text: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    for poll in 0.. {
      let id = format!("queued-{poll}");
      self.send_command(
        &id,
        &json!({ "type": "get_queue", "activeSessionId": session_id }),
      );
      let response = self.read_response(&id);
      let queued = ["steering", "followUp"].iter().any(|lane| {
        response["data"][lane]
          .as_array()
          .is_some_and(|items| items.iter().any(|item| item == text))
      });
      if queued {
        return;
      }
      assert!(
        Instant::now() < deadline,
        "{text:?} never queued: {response}"
      );
      std::thread::sleep(Duration::from_millis(20));
    }
  }
}

static SERIAL: Mutex<()> = Mutex::new(());

fn serial_lock() -> std::sync::MutexGuard<'static, ()> {
  match SERIAL.lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  }
}

fn scripted_session(
  dir: &std::path::Path,
  agent_dir: &std::path::Path,
) -> (Daemon, Client, String, std::path::PathBuf) {
  scripted_session_with(dir, agent_dir, &json!([ { "text": "ack", "delayMs": 10 } ]))
}

fn scripted_session_with(
  dir: &std::path::Path,
  agent_dir: &std::path::Path,
  responses: &Value,
) -> (Daemon, Client, String, std::path::PathBuf) {
  let socket = dir.join("daemon.sock");
  let daemon = spawn_daemon(&socket, agent_dir);
  let (mut client, _hello) = Client::connect(&socket);
  let script_path = dir.join("script.json");
  std::fs::write(&script_path, json!({ "responses": responses }).to_string())
    .expect("write script");
  client.send_command(
    "create-1",
    &json!({
        "type": "create",
        "config": {
            "cwd": dir.to_string_lossy(),
            "sessionDir": agent_dir.join("sessions").to_string_lossy(),
            "script": script_path.to_string_lossy(),
        },
    }),
  );
  let created = client.read_response("create-1");
  assert_eq!(created["success"], true, "create failed: {created}");
  let session_id = created["data"]["id"]
    .as_str()
    .or_else(|| created["data"]["sessionId"].as_str())
    .expect("session id")
    .to_string();
  (daemon, client, session_id, socket)
}

#[test]
fn wave_b6_rlm_surface_wire_shapes() {
  let _serial = serial_lock();
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  let (_daemon, mut client, session_id, _socket) = scripted_session(dir.path(), &agent_dir);

  client.send_command(
    "r1",
    &json!({ "type": "cancel_rlm_child", "activeSessionId": session_id, "childId": "ghost" }),
  );
  let response = client.read_response("r1");
  assert_eq!(response["success"], true, "{response}");
  assert_eq!(response["data"], json!({ "cancelled": false }));

  client.send_command(
    "r2",
    &json!({ "type": "delete_rlm_subagent", "activeSessionId": session_id, "childId": "ghost" }),
  );
  let response = client.read_response("r2");
  assert_eq!(response["success"], true, "{response}");
  assert_eq!(response["data"], json!({ "deleted": false }));

  client.send_command(
    "r3",
    &json!({ "type": "set_rlm_max_depth", "activeSessionId": session_id, "maxDepth": 3 }),
  );
  let response = client.read_response("r3");
  assert_eq!(response["success"], true, "{response}");
  assert_eq!(
    response["data"],
    json!({ "maxDepth": 3, "source": "chat", "globalSaved": false })
  );
}

#[test]
fn wave_b7_agent_messages_wire_shapes() {
  let _serial = serial_lock();
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");

  {
    let socket = dir.path().join("daemon.sock");
    let _daemon = spawn_daemon(&socket, &agent_dir);
    let (mut client, _hello) = Client::connect(&socket);
    client.send_command("s0", &json!({ "type": "agent_messages_status" }));
    let response = client.read_response("s0");
    assert_eq!(response["success"], true, "{response}");
    assert_eq!(response["data"], json!({ "paused": false, "limits": {} }));

    client.send_command("p0", &json!({ "type": "agent_messages_pause" }));
    let response = client.read_response("p0");
    assert_eq!(response["success"], true, "{response}");
    assert_eq!(response["data"], Value::Null);
  }

  {
    let (_daemon, mut client, session_id, _socket) = scripted_session(dir.path(), &agent_dir);
    client.send_command("s1", &json!({ "type": "agent_messages_status" }));
    let response = client.read_response("s1");
    assert_eq!(response["success"], true, "{response}");
    assert_eq!(
      response["data"],
      json!({
          "paused": false,
          "maxMessageChars": 16384,
          "maxPendingPerSession": 20,
          "rateLimitCapacity": 3,
          "rateLimitRefillMs": 1000,
      })
    );

    client.send_command("p1", &json!({ "type": "agent_messages_pause" }));
    let response = client.read_response("p1");
    assert_eq!(response["success"], true, "{response}");
    assert_eq!(response["data"]["paused"], json!(true));

    client.send_command(
      "m1",
      &json!({
          "type": "send_message",
          "targetActiveSessionId": session_id,
          "message": "while paused",
      }),
    );
    let response = client.read_response("m1");
    assert_eq!(response["success"], false, "{response}");
    assert_eq!(response["error"], "Agent messaging is paused");

    client.send_command("r1", &json!({ "type": "agent_messages_resume" }));
    let response = client.read_response("r1");
    assert_eq!(response["success"], true, "{response}");
    assert_eq!(response["data"]["paused"], json!(false));

    client.send_command(
      "m2",
      &json!({
          "type": "send_message",
          "targetActiveSessionId": session_id,
          "message": "hello again",
      }),
    );
    let response = client.read_response("m2");
    assert_eq!(response["success"], true, "{response}");
    client.send_command(
      "c1",
      &json!({ "type": "agent_messages_clear", "activeSessionId": session_id }),
    );
    let response = client.read_response("c1");
    assert_eq!(response["success"], true, "{response}");
    assert_eq!(response["data"], json!({ "steering": [], "followUp": [] }));
  }
}

#[test]
fn wave_b8_session_input_pause_wire_shapes() {
  let _serial = serial_lock();
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  let (_daemon, mut client, session_id, _socket) = scripted_session(dir.path(), &agent_dir);

  client.send_command(
        "pa-0",
        &json!({ "type": "acquire_session_input_pause", "activeSessionId": "bogus-1", "leaseKey": "k" }),
    );
  let response = client.read_response("pa-0");
  assert_eq!(response["success"], false, "{response}");
  assert_eq!(response["error"], "Unknown active session: bogus-1");

  client.send_command(
        "pa-1",
        &json!({ "type": "acquire_session_input_pause", "activeSessionId": session_id, "leaseKey": "lease-a" }),
    );
  let response = client.read_response("pa-1");
  assert_eq!(response["success"], true, "{response}");
  let pause_id = response["data"]["pauseId"]
    .as_str()
    .expect("pause id")
    .to_string();
  assert_ne!(pause_id, "");

  client.send_command(
        "pa-2",
        &json!({ "type": "acquire_session_input_pause", "activeSessionId": session_id, "leaseKey": "lease-a" }),
    );
  let response = client.read_response("pa-2");
  assert_eq!(response["success"], true, "{response}");
  assert_eq!(response["data"]["pauseId"], json!(pause_id));

  client.send_command(
        "pa-3",
        &json!({ "type": "release_session_input_pause", "activeSessionId": "other-session", "pauseId": pause_id }),
    );
  let response = client.read_response("pa-3");
  assert_eq!(response["success"], false, "{response}");
  assert_eq!(
    response["error"],
    format!("Session input pause belongs to another session: {pause_id}")
  );

  client.send_command(
        "pa-4",
        &json!({ "type": "release_session_input_pause", "activeSessionId": session_id, "pauseId": pause_id }),
    );
  let response = client.read_response("pa-4");
  assert_eq!(response["success"], true, "{response}");
  client.send_command(
        "pa-5",
        &json!({ "type": "release_session_input_pause", "activeSessionId": session_id, "pauseId": pause_id }),
    );
  let response = client.read_response("pa-5");
  assert_eq!(response["success"], true, "{response}");
  assert_eq!(response["data"], Value::Null);
}

#[test]
fn wave_b8_held_pause_gates_queued_input() {
  let _serial = serial_lock();
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");

  let socket = dir.path().join("daemon2.sock");
  let daemon = spawn_daemon(&socket, &agent_dir);
  let _ = &daemon;
  let (mut client, _hello) = Client::connect(&socket);
  let script_path = dir.path().join("slow-script.json");
  std::fs::write(
    &script_path,
    json!({ "responses": [
            { "text": "slow", "delayMs": 400 },
            { "text": "second", "delayMs": 10 },
        ] })
    .to_string(),
  )
  .expect("write script");
  client.send_command(
    "create-1",
    &json!({
        "type": "create",
        "config": {
            "cwd": dir.path().to_string_lossy(),
            "sessionDir": agent_dir.join("sessions").to_string_lossy(),
            "script": script_path.to_string_lossy(),
        },
    }),
  );
  let created = client.read_response("create-1");
  assert_eq!(created["success"], true, "create failed: {created}");
  let session_id = created["data"]["id"]
    .as_str()
    .or_else(|| created["data"]["sessionId"].as_str())
    .expect("session id")
    .to_string();

  client.send_command(
    "p-1",
    &json!({ "type": "prompt", "activeSessionId": session_id, "message": "go" }),
  );
  let _ = client.read_response("p-1");
  client.send_command(
    "s-1",
    &json!({ "type": "steer", "activeSessionId": session_id, "message": "queued text" }),
  );
  let response = client.read_response("s-1");
  assert_eq!(response["success"], true, "{response}");

  client.send_command(
        "pa-1",
        &json!({ "type": "acquire_session_input_pause", "activeSessionId": session_id, "leaseKey": "gate" }),
    );
  let response = client.read_response("pa-1");
  assert_eq!(response["success"], true, "{response}");
  let pause_id = response["data"]["pauseId"]
    .as_str()
    .expect("pause id")
    .to_string();

  std::thread::sleep(Duration::from_millis(700));
  client.send_command(
    "q-1",
    &json!({ "type": "get_queue", "activeSessionId": session_id }),
  );
  let response = client.read_response("q-1");
  assert_eq!(response["success"], true, "{response}");
  assert_eq!(
    response["data"]["steering"],
    json!(["queued text"]),
    "the queued steer stays held behind the pause: {response}"
  );

  client.send_command(
        "pa-2",
        &json!({ "type": "release_session_input_pause", "activeSessionId": session_id, "pauseId": pause_id }),
    );
  let response = client.read_response("pa-2");
  assert_eq!(response["success"], true, "{response}");
  client.send_command(
    "w-2",
    &json!({ "type": "wait_for_idle", "activeSessionId": session_id }),
  );
  let response = client.read_response("w-2");
  assert_eq!(response["success"], true, "{response}");
  client.send_command(
    "q-2",
    &json!({ "type": "get_queue", "activeSessionId": session_id }),
  );
  let response = client.read_response("q-2");
  assert_eq!(response["data"]["steering"], json!([]), "{response}");
}

#[test]
fn wave_b9_session_navigation_wire_shapes() {
  let _serial = serial_lock();
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  let (_daemon, mut client, session_id, _socket) = scripted_session(dir.path(), &agent_dir);

  client.send_command(
    "n-1",
    &json!({ "type": "new_session", "activeSessionId": session_id }),
  );
  let response = client.read_response("n-1");
  assert_eq!(response["success"], true, "{response}");
  assert_eq!(response["data"], json!({ "cancelled": false }));

  client.send_command(
        "i-0",
        &json!({ "type": "import_jsonl", "activeSessionId": session_id, "inputPath": "/tmp/no-such-import.jsonl" }),
    );
  let response = client.read_response("i-0");
  assert_eq!(response["success"], false, "{response}");
  assert_eq!(
    response["error"],
    "File not found: /tmp/no-such-import.jsonl"
  );

  let imported = dir.path().join("imported.jsonl");
  std::fs::write(
        &imported,
        concat!(
            r#"{"type":"session","id":"imported-1","timestamp":"2026-01-01T00:00:00Z","cwd":"","version":1}"#, "\n",
            r#"{"type":"message","id":"m1","message":{"role":"user","content":[{"type":"text","text":"imported question"}]}}"#, "\n",
        ),
    )
    .expect("write import");
  client.send_command(
        "i-1",
        &json!({ "type": "import_jsonl", "activeSessionId": session_id, "inputPath": imported.to_string_lossy() }),
    );
  let response = client.read_response("i-1");
  assert_eq!(response["success"], true, "{response}");
  assert_eq!(response["data"], json!({ "cancelled": false }));

  client.send_command(
        "s-1",
        &json!({ "type": "switch_session", "activeSessionId": session_id, "sessionPath": imported.to_string_lossy() }),
    );
  let response = client.read_response("s-1");
  assert_eq!(response["success"], true, "{response}");
  assert_eq!(response["data"], json!({ "cancelled": false }));
  client.send_command(
        "s-2",
        &json!({ "type": "switch_session", "activeSessionId": session_id, "sessionPath": "/tmp/missing-switch.jsonl" }),
    );
  let response = client.read_response("s-2");
  assert_eq!(response["success"], false, "{response}");
}

#[test]
fn wave_b9_prompt_admission_wire_shapes() {
  let _serial = serial_lock();
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");

  let gate = dir.path().join("hold.sock");
  let gate_listener = std::os::unix::net::UnixListener::bind(&gate).expect("bind the hold gate");
  let (_daemon, mut client, session_id, _socket) = scripted_session_with(
    dir.path(),
    &agent_dir,
    &json!([
        { "text": "slow", "holdUntilReleased": gate },
        { "text": "second", "delayMs": 10 },
    ]),
  );

  client.send_command(
        "c-0",
        &json!({ "type": "cancel_prompt_admission", "activeSessionId": session_id, "admissionId": "never-registered" }),
    );
  let response = client.read_response("c-0");
  assert_eq!(response["data"], json!({ "status": "unknown" }));

  client.send_command(
    "p-0",
    &json!({ "type": "prompt", "activeSessionId": session_id, "message": "x", "admissionId": "" }),
  );
  let response = client.read_response("p-0");
  assert_eq!(response["success"], false, "{response}");
  assert_eq!(response["command"], "parse");
  assert_eq!(response["error"], "admissionId must not be empty");
  for id in ["missing-1", "missing-2"] {
    client.send_command(
            id,
            &json!({ "type": "prompt", "activeSessionId": "bogus-1", "message": "x", "admissionId": "retry" }),
        );
    let response = client.read_response(id);
    assert_eq!(response["success"], false, "{response}");
    assert_eq!(response["error"], "Unknown active session: bogus-1");
  }

  client.send_command(
    "p-1",
    &json!({ "type": "prompt", "activeSessionId": session_id, "message": "go" }),
  );
  let _ = client.read_response("p-1");
  let (held, _) = gate_listener
    .accept()
    .expect("the slow turn's request reaches the gate");
  client.send_command(
        "p-2",
        &json!({ "type": "prompt_and_wait", "activeSessionId": session_id, "message": "queued behind", "admissionId": "adm-1" }),
    );
  client.wait_until_queued(&session_id, "queued behind");

  client.send_command(
        "c-1",
        &json!({ "type": "cancel_prompt_admission", "activeSessionId": session_id, "admissionId": "adm-1", "cancelOwned": true }),
    );
  let (response, mut lines) = client.read_response_and_lines("c-1");
  assert_eq!(response["success"], true, "{response}");
  assert_eq!(response["data"], json!({ "status": "owned" }));
  let response = match lines
    .iter()
    .position(|line| line.get("id").and_then(|v| v.as_str()) == Some("p-2"))
  {
    Some(index) => lines.remove(index).expect("buffered p-2 response"),
    None => client.read_response("p-2"),
  };
  assert_eq!(response["success"], false, "{response}");
  drop(held);

  std::thread::sleep(Duration::from_millis(700));
  client.send_command(
    "q-1",
    &json!({ "type": "get_queue", "activeSessionId": session_id }),
  );
  let response = client.read_response("q-1");
  assert_eq!(response["data"]["steering"], json!([]), "{response}");
  assert_eq!(response["data"]["followUp"], json!([]), "{response}");

  client.send_command(
        "p-3",
        &json!({ "type": "prompt", "activeSessionId": session_id, "message": "non-wait", "admissionId": "adm-3" }),
    );
  let response = client.read_response("p-3");
  assert_eq!(response["success"], true, "{response}");
  client.send_command(
        "c-3",
        &json!({ "type": "cancel_prompt_admission", "activeSessionId": session_id, "admissionId": "adm-3", "cancelOwned": true }),
    );
  let response = client.read_response("c-3");
  assert_eq!(response["data"], json!({ "status": "unknown" }));

  client.send_command(
        "c-2",
        &json!({ "type": "cancel_prompt_admission", "activeSessionId": session_id, "admissionId": "adm-2" }),
    );
  let response = client.read_response("c-2");
  assert_eq!(response["data"], json!({ "status": "unknown" }));
}

#[test]
fn wave_b9_owned_session_lifecycle_wire_shapes() {
  let _serial = serial_lock();
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  let socket = dir.path().join("daemon.sock");
  let _daemon = spawn_daemon(&socket, &agent_dir);
  let (mut client, _hello) = Client::connect(&socket);
  let script_path = dir.path().join("script.json");
  std::fs::write(
    &script_path,
    json!({ "responses": [ { "text": "ack", "delayMs": 10 } ] }).to_string(),
  )
  .expect("write script");
  client.send_command(
    "create-1",
    &json!({
        "type": "create",
        "lifecycle": "client_owned",
        "config": {
            "cwd": dir.path().to_string_lossy(),
            "sessionDir": agent_dir.join("sessions").to_string_lossy(),
            "script": script_path.to_string_lossy(),
        },
    }),
  );
  let created = client.read_response("create-1");
  assert_eq!(created["success"], true, "create failed: {created}");
  let session_id = created["data"]["id"]
    .as_str()
    .or_else(|| created["data"]["sessionId"].as_str())
    .expect("session id")
    .to_string();

  client.send_command(
    "pr-1",
    &json!({ "type": "promote_owned_session", "activeSessionId": session_id }),
  );
  let response = client.read_response("pr-1");
  assert_eq!(response["success"], true, "{response}");
  assert!(response["data"]["id"].is_string(), "{response}");

  let (mut foreign, _hello) = Client::connect(&socket);
  foreign.send_command(
    "pr-2",
    &json!({ "type": "promote_owned_session", "activeSessionId": session_id }),
  );
  let response = foreign.read_response("pr-2");
  assert_eq!(response["success"], false, "{response}");
  assert_eq!(response["error"], "Session is not owned by this client");

  client.send_command(
    "pr-3",
    &json!({ "type": "promote_owned_session", "activeSessionId": session_id }),
  );
  let response = client.read_response("pr-3");
  assert_eq!(response["success"], true, "{response}");
  assert!(response["data"]["id"].is_string(), "{response}");

  client.send_command(
    "rt-1",
    &json!({ "type": "retry_worker", "activeSessionId": session_id }),
  );
  let response = client.read_response("rt-1");
  assert_eq!(response["success"], true, "{response}");
  assert!(response["data"]["id"].is_string(), "{response}");

  client.send_command(
    "co-1",
    &json!({ "type": "complete_owned_session", "activeSessionId": session_id }),
  );
  let response = client.read_response("co-1");
  assert_eq!(response["success"], false, "{response}");
  assert_eq!(response["error"], "Session is not owned by this client");
}
