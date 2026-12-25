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
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/process.rs"]
mod process;
use daemon::supervisor_command;
use process::Daemon;

fn spawn_supervisor(socket: &Path, agent_dir: &Path) -> Daemon {
  std::fs::create_dir_all(agent_dir).expect("agent dir");
  Daemon::spawn_listening(
    supervisor_command(socket, agent_dir).env_remove("EUKHE_CODING_AGENT_DIR"),
    socket,
    Duration::from_secs(10),
  )
}

fn process_alive(pid: u32) -> bool {
  let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
    return false;
  };
  let Some((_, rest)) = stat.rsplit_once(')') else {
    return false;
  };
  let state = rest.split_whitespace().next().unwrap_or_default();
  !state.starts_with('Z') && !state.starts_with('X')
}

struct Client {
  reader: BufReader<UnixStream>,
  writer: UnixStream,
}

impl Client {
  fn connect(socket: &Path) -> Client {
    let stream = eukhe_types::platform::transport::connect_std(socket).expect("connect");
    let writer = stream.try_clone().expect("clone");
    let mut client = Client {
      reader: BufReader::new(stream),
      writer,
    };
    let hello = client.read_line();
    assert_eq!(hello["type"], "daemon_hello");
    client
  }

  fn read_line(&mut self) -> Value {
    let mut line = String::new();
    let deadline = Instant::now() + Duration::from_mins(5);
    self
      .reader
      .get_mut()
      .set_read_timeout(Some(Duration::from_millis(100)))
      .expect("timeout");
    loop {
      match self.reader.read_line(&mut line) {
        Ok(0) => panic!("supervisor closed the connection"),
        Ok(_) if line.trim().is_empty() => line.clear(),
        Ok(_) => return serde_json::from_str(line.trim()).expect("parse line"),
        Err(error) => {
          assert!(
            Instant::now() < deadline,
            "timed out waiting for supervisor line: {error}"
          );
        }
      }
    }
  }

  fn send_command(&mut self, id: &str, command: &Value) {
    let mut line = serde_json::to_string(&json!({
        "type": "command",
        "id": id,
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "command": command,
    }))
    .expect("serialize command");
    line.push('\n');
    self.writer.write_all(line.as_bytes()).expect("send");
    self.writer.flush().expect("flush");
  }

  fn request(&mut self, id: &str, command: &Value) -> Value {
    self.send_command(id, command);
    loop {
      let response = self.read_line();
      if response.get("id").and_then(Value::as_str) == Some(id) {
        return response;
      }
    }
  }
}

struct Session {
  active_id: String,
  session_id: String,
}

fn create_session(client: &mut Client, id: &str, dir: &Path, agent_dir: &Path) -> Session {
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).expect("session dir");
  let script = write_script(dir);
  let created = client.request(
    id,
    &json!({
        "type": "create",
        "config": {
            "cwd": dir.to_string_lossy(),
            "sessionDir": sessions_dir.to_string_lossy(),
            "script": script.to_string_lossy(),
            "name": "stop-escalation",
        },
    }),
  );
  assert_eq!(created["success"], true, "create failed: {created}");
  Session {
    active_id: created["data"]["activeSessionId"]
      .as_str()
      .or_else(|| created["data"]["id"].as_str())
      .expect("active session id")
      .to_string(),
    session_id: created["data"]["sessionId"]
      .as_str()
      .expect("durable session id")
      .to_string(),
  }
}

fn write_script(dir: &Path) -> PathBuf {
  let script = dir.join("faux.json");
  std::fs::write(
    &script,
    json!({
        "engine": "faux",
        "responses": [{ "text": "the lane works on" }],
    })
    .to_string(),
  )
  .expect("write faux script");
  script
}

fn session_file_of(client: &mut Client, active_id: &str) -> PathBuf {
  let stats = client.request(
    "stats",
    &json!({ "type": "get_session_stats", "activeSessionId": active_id }),
  );
  assert_eq!(stats["success"], true, "stats failed: {stats}");
  PathBuf::from(
    stats["data"]["sessionFile"]
      .as_str()
      .expect("session file in stats"),
  )
}

fn worker_descriptor_of(agent_dir: &Path, socket: &Path, session_id: &str) -> (PathBuf, u32) {
  let descriptor_dir = eukhe_daemon::descriptor::descriptor_dir(agent_dir, socket);
  let found = std::fs::read_dir(&descriptor_dir)
    .expect("descriptor dir readable")
    .filter_map(Result::ok)
    .map(|entry| entry.path())
    .find(|path| {
      path.extension().and_then(|extension| extension.to_str()) == Some("json")
        && std::fs::read_to_string(path).is_ok_and(|content| content.contains(session_id))
    })
    .expect("the session worker's descriptor");
  let descriptor: Value =
    serde_json::from_str(&std::fs::read_to_string(&found).expect("descriptor readable"))
      .expect("descriptor json");
  let pid = descriptor["pid"].as_u64().expect("worker pid") as u32;
  (found, pid)
}

fn session_state(session_file: &Path) -> String {
  eukhe_daemon::session_store::read_session_info(session_file)
    .and_then(|info| info.state)
    .unwrap_or_default()
}

#[test]
fn a_hung_worker_is_killed_within_the_escalation_window_and_its_lease_frees() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(agent_dir.join("sessions")).expect("sessions dir");
  let socket = dir.path().join("escalation.sock");
  let daemon = spawn_supervisor(&socket, &agent_dir);
  let mut client = Client::connect(&socket);
  let session = create_session(&mut client, "create", dir.path(), &agent_dir);
  let session_file = session_file_of(&mut client, &session.active_id);
  let (descriptor, worker_pid) = worker_descriptor_of(&agent_dir, &socket, &session.session_id);
  let worker_socket = PathBuf::from(
    serde_json::from_str::<Value>(&std::fs::read_to_string(&descriptor).expect("descriptor"))
      .expect("descriptor json")["socketPath"]
      .as_str()
      .expect("worker socket path"),
  );
  assert!(
    eukhe_types::platform::endpoints::endpoint_exists(&worker_socket),
    "the live worker's socket exists"
  );

  assert!(
    eukhe_daemon::lease::acquire_runtime_session_lease(&session_file, &agent_dir).is_err(),
    "the live worker must hold the session lease"
  );

  let stopped = Command::new("kill")
    .arg("-STOP")
    .arg(worker_pid.to_string())
    .status()
    .expect("SIGSTOP the worker");
  assert!(stopped.success(), "SIGSTOP must reach the worker");
  let deadline = Instant::now() + Duration::from_secs(30);
  while !std::fs::read_dir(format!("/proc/{worker_pid}/task"))
    .expect("the worker's threads")
    .flatten()
    .all(|task| {
      std::fs::read_to_string(task.path().join("stat")).is_ok_and(|stat| {
        stat
          .rsplit_once(')')
          .is_some_and(|(_, rest)| rest.trim_start().starts_with('T'))
      })
    })
  {
    assert!(
      Instant::now() < deadline,
      "the worker never stopped after SIGSTOP"
    );
    std::thread::sleep(Duration::from_millis(5));
  }

  let sent = Instant::now();
  let killed = client.request(
    "kill",
    &json!({ "type": "kill", "activeSessionId": session.active_id }),
  );
  let elapsed = sent.elapsed();
  assert_eq!(
    killed["success"], true,
    "the forced stop completes the kill: {killed}"
  );
  assert_eq!(
    killed["data"]["stopOutcome"], "forcedEffectsUnknown",
    "a forced stop is recorded as effects-unknown: {killed}"
  );
  let graces = Duration::from_millis(2 * eukhe_daemon::timeouts::derived().stop_grace_ms);
  let escalation = Duration::from_millis(
    eukhe_daemon::timeouts::WORKER_TERM_GRACE_MS + eukhe_daemon::timeouts::WORKER_KILL_VERIFY_MS,
  );
  assert!(
    elapsed >= graces,
    "the stop graces must run before the escalation: {elapsed:?}"
  );
  assert!(
    elapsed <= graces + escalation + Duration::from_secs(5),
    "the escalation must stay bounded: {elapsed:?}"
  );

  assert!(
    !process_alive(worker_pid),
    "the escalation must have killed the hung worker"
  );
  assert!(
    !descriptor.exists(),
    "the provably-dead worker's descriptor must be gone"
  );
  assert!(
    !eukhe_types::platform::endpoints::endpoint_exists(&worker_socket),
    "the escalated stop must remove the dead worker's socket"
  );
  assert_eq!(session_state(&session_file), "archived");

  let lease = eukhe_daemon::lease::acquire_runtime_session_lease(&session_file, &agent_dir)
    .expect("the dead worker's lease must be reclaimable");
  drop(lease);
  let reopened = client.request(
    "reopen",
    &json!({
        "type": "create",
        "sessionPath": session_file.to_string_lossy(),
        "config": {
            "cwd": dir.path().to_string_lossy(),
            "sessionDir": agent_dir.join("sessions").to_string_lossy(),
            "script": write_script(dir.path()).to_string_lossy(),
            "name": "stop-escalation",
        },
    }),
  );
  assert_eq!(
    reopened["success"], true,
    "the stopped session must reopen: {reopened}"
  );

  let reopened_id = reopened["data"]["activeSessionId"]
    .as_str()
    .or_else(|| reopened["data"]["id"].as_str())
    .expect("reopened session id");
  let cleaned = client.request(
    "cleanup",
    &json!({ "type": "kill", "activeSessionId": reopened_id }),
  );
  assert_eq!(cleaned["success"], true, "cleanup kill failed: {cleaned}");

  drop(client);
  drop(daemon);
}

#[test]
fn a_well_behaved_worker_keeps_the_clean_stop() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(agent_dir.join("sessions")).expect("sessions dir");
  let socket = dir.path().join("clean.sock");
  let daemon = spawn_supervisor(&socket, &agent_dir);
  let mut client = Client::connect(&socket);
  let session = create_session(&mut client, "create", dir.path(), &agent_dir);
  let session_file = session_file_of(&mut client, &session.active_id);
  let (descriptor, worker_pid) = worker_descriptor_of(&agent_dir, &socket, &session.session_id);

  let sent = Instant::now();
  let killed = client.request(
    "kill",
    &json!({ "type": "kill", "activeSessionId": session.active_id }),
  );
  let elapsed = sent.elapsed();
  assert_eq!(killed["success"], true, "kill failed: {killed}");
  assert!(
    elapsed <= Duration::from_secs(25),
    "the clean stop must not wait out a route budget: {elapsed:?}"
  );

  let deadline = Instant::now() + Duration::from_secs(15);
  while process_alive(worker_pid) && Instant::now() < deadline {
    std::thread::sleep(Duration::from_millis(50));
  }
  assert!(
    !process_alive(worker_pid),
    "the worker must exit on the stop"
  );
  assert!(
    !descriptor.exists(),
    "the cleanly stopped worker's descriptor must be gone"
  );
  assert_eq!(session_state(&session_file), "archived");
  let log = std::fs::read_to_string(eukhe_daemon::paths::daemon_log_path(&socket, &agent_dir))
    .unwrap_or_default();
  assert!(
    !log.contains("survived the shutdown escalation"),
    "the clean stop must not log a survivor: {log}"
  );
  let lease = eukhe_daemon::lease::acquire_runtime_session_lease(&session_file, &agent_dir)
    .expect("the stopped session's lease must be free");
  drop(lease);
  let reopened = client.request(
    "reopen",
    &json!({
        "type": "create",
        "sessionPath": session_file.to_string_lossy(),
        "config": {
            "cwd": dir.path().to_string_lossy(),
            "sessionDir": agent_dir.join("sessions").to_string_lossy(),
            "script": write_script(dir.path()).to_string_lossy(),
            "name": "stop-escalation",
        },
    }),
  );
  assert_eq!(
    reopened["success"], true,
    "the stopped session must reopen: {reopened}"
  );

  let reopened_id = reopened["data"]["activeSessionId"]
    .as_str()
    .or_else(|| reopened["data"]["id"].as_str())
    .expect("reopened session id");
  let cleaned = client.request(
    "cleanup",
    &json!({ "type": "kill", "activeSessionId": reopened_id }),
  );
  assert_eq!(cleaned["success"], true, "cleanup kill failed: {cleaned}");

  drop(client);
  drop(daemon);
}
