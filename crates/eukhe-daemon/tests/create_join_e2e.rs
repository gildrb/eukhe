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
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/process.rs"]
mod process;
use daemon::daemon_command;
use process::{wait_socket_file, Daemon};

fn spawn_worker(dir: &Path, socket: &Path, token: &str) -> Daemon {
  std::fs::create_dir_all(dir.join("agent")).expect("agent dir");
  Daemon::spawn(
    daemon_command()
      .arg("worker")
      .env(eukhe_daemon::worker::WORKER_ROLE_ENV, "1")
      .env(eukhe_daemon::worker::WORKER_TOKEN_ENV, token)
      .env(
        eukhe_daemon::worker::WORKER_ACTIVE_SESSION_ID_ENV,
        "create-join",
      )
      .env(eukhe_daemon::worker::WORKER_SOCKET_ENV, socket)
      .env(
        eukhe_daemon::worker::WORKER_SUPERVISOR_SOCKET_ENV,
        dir.join("absent-supervisor.sock"),
      )
      .env(
        eukhe_daemon::worker::WORKER_RECOVERY_JOURNAL_ENV,
        dir.join("recovery.jsonl"),
      )
      .env(eukhe_daemon::worker::WORKER_CWD_ENV, dir)
      .env("EUKHE_CODING_AGENT_DIR", dir.join("agent"))
      .env_remove("EUKHE_MODEL")
      .env_remove("EUKHE_MODEL_PROVIDER")
      .env(
        eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
        "15000",
      )
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null()),
    socket,
  )
}

#[path = "support/worker_frames.rs"]
mod worker_frames;
type WorkerClient = worker_frames::WorkerClient<20>;

impl WorkerClient {
  fn connect(socket: &Path, token: &str) -> Self {
    let stream =
      eukhe_types::platform::transport::connect_std(socket).expect("connect worker socket");
    stream
      .set_read_timeout(Some(Duration::from_millis(100)))
      .expect("set timeout");
    let mut client = WorkerClient { stream };
    let (header, _payload) = client.read_frame();
    assert_eq!(header["outboundType"], "daemon_hello", "worker hello");
    let auth = client.request(
      "worker_auth",
      &json!({
          "token": token,
          "supervisorGeneration": "sup:create-join",
          "supervisorPid": 1,
          "supervisorSocketPath": "/nonexistent/supervisor.sock",
      }),
    );
    assert_eq!(auth["success"], true, "worker auth failed: {auth}");
    client
  }

  fn fire(&mut self, command_type: &str, payload: &Value) -> String {
    let request_id = format!("req-{command_type}-{}", std::process::id());
    self.send_frame(
      &json!({
          "kind": "command",
          "requestId": request_id,
          "commandType": command_type,
      }),
      payload,
    );
    request_id
  }

  fn wait_response(&mut self, request_id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
      assert!(Instant::now() < deadline, "no response for {request_id}");
      let (header, body) = self.read_frame();
      if header["outboundType"].as_str() == Some("response")
        && header["requestId"].as_str() == Some(request_id)
      {
        return serde_json::from_slice(&body).expect("response body");
      }
    }
  }

  fn request(&mut self, command_type: &str, payload: &Value) -> Value {
    let request_id = self.fire(command_type, payload);
    self.wait_response(&request_id)
  }
}

fn write_models_json(agent_dir: &Path) {
  std::fs::create_dir_all(agent_dir).expect("agent dir");
  std::fs::write(
    agent_dir.join("models.json"),
    json!({
        "providers": {
            "battery": {
                "api": "openai-completions",
                "baseUrl": "http://127.0.0.1:9",
                "apiKey": "sk-battery",
                "models": [
                    {
                        "id": "mock-1",
                        "name": "Mock 1",
                        "api": "openai-completions",
                        "contextWindow": 128_000,
                        "maxTokens": 4096,
                    }
                ]
            }
        }
    })
    .to_string(),
  )
  .expect("write models.json");
}

fn write_padded_session_file(dir: &Path) -> PathBuf {
  let id = uuid::Uuid::now_v7().to_string();
  let mut lines = vec![
    json!({"type": "session", "version": 3, "id": id, "timestamp": "2026-01-01T00:00:00.000Z",
            "cwd": dir.to_str().expect("utf8 dir")}),
    json!({"type": "model_change", "id": "m0", "parentId": null,
            "timestamp": "2026-01-01T00:00:00.000Z", "provider": "battery", "modelId": "mock-1"}),
  ];
  let mut parent = "m0".to_string();
  for index in 0..2_000 {
    let entry_id = format!("f{index}");
    lines.push(json!({
            "type": "message", "id": entry_id, "parentId": parent,
            "timestamp": "2026-01-01T00:00:00.000Z",
            "message": {"role": "user", "content": format!("filler {index}"), "timestamp": index as u64},
        }));
    parent = entry_id;
  }
  let mut body = String::new();
  for line in &lines {
    body.push_str(&line.to_string());
    body.push('\n');
  }
  let path = dir.join(eukhe_daemon::session_store::session_file_name(&id));
  std::fs::write(&path, body).expect("write session file");
  path
}

#[test]
fn concurrent_creates_join_the_first_create() {
  let dir = std::env::temp_dir().join(format!("pa-create-join-{}-{}", std::process::id(), line!()));
  std::fs::create_dir_all(&dir).expect("temp dir");
  let socket = dir.join("worker.sock");
  write_models_json(&dir.join("agent"));
  let session_path = write_padded_session_file(&dir);
  let token = "create-join-token";
  let mut worker = spawn_worker(&dir, &socket, token);
  wait_socket_file(&socket, Duration::from_secs(15));

  let payload = json!({
      "sessionPath": session_path.to_string_lossy(),
      "cwd": dir.to_string_lossy(),
  });
  let mut first = WorkerClient::connect(&socket, token);
  let mut second = WorkerClient::connect(&socket, token);
  let first_id = first.fire("create", &payload);
  let second_id = second.fire("create", &payload);
  let first_response = first.wait_response(&first_id);
  let second_response = second.wait_response(&second_id);
  assert_eq!(
    first_response["success"], true,
    "first create failed: {first_response}"
  );
  assert_eq!(
    second_response["success"], true,
    "second create failed: {second_response}"
  );
  assert_eq!(
    first_response["data"]["sessionId"], second_response["data"]["sessionId"],
    "both creates answer the same created session"
  );

  let shutdown = first.request("shutdown", &json!({}));
  assert_eq!(shutdown["success"], true, "shutdown failed: {shutdown}");
  let deadline = Instant::now() + Duration::from_secs(10);
  loop {
    if worker.child.try_wait().expect("worker wait").is_some() {
      break;
    }
    assert!(
      Instant::now() < deadline,
      "worker did not exit after shutdown"
    );
    std::thread::sleep(Duration::from_millis(20));
  }

  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .expect("runtime");
  let transcript = runtime
    .block_on(eukhe_core::durable::read_main_transcript(
      &eukhe_core::durable::SessionLocation::Legacy(session_path),
      &eukhe_chord::context::BACKGROUND_CONTEXT,
    ))
    .expect("read the imported session storage");
  let user_rows = transcript
    .entries
    .iter()
    .filter(|entry| entry.kind == "pi.user")
    .count();
  assert_eq!(
    user_rows, 2_000,
    "a joined create imports the session exactly once"
  );
  let _ = std::fs::remove_dir_all(&dir);
}
