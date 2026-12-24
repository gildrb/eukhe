#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/process.rs"]
mod process;
use daemon::daemon_command;
use process::{wait_socket_file, Daemon};

#[cfg(not(target_os = "linux"))]
use daemon::supervisor_command;
#[cfg(not(target_os = "linux"))]
use std::os::unix::fs::MetadataExt;
#[cfg(not(target_os = "linux"))]
use std::path::PathBuf;
#[cfg(not(target_os = "linux"))]
use std::process::Command;

const BIND_CAPTURE_GAP_MS: &str = "2000";

#[cfg(not(target_os = "linux"))]
fn socket_identity(path: &Path) -> (u64, u64) {
  let metadata = std::fs::symlink_metadata(path).expect("stat socket file");
  (metadata.dev(), metadata.ino())
}

#[cfg(not(target_os = "linux"))]
fn rename_bound_socket_aside(socket: &Path) -> PathBuf {
  let aside: PathBuf = socket.parent().expect("socket parent").join(format!(
    "{}.poisoned-aside",
    socket
      .file_name()
      .expect("socket file name")
      .to_string_lossy()
  ));
  std::fs::rename(socket, &aside).expect("rename the bound socket file aside");
  aside
}

#[cfg(not(target_os = "linux"))]
fn bind_poisoning_successor(socket: &Path) -> (UnixListener, (u64, u64)) {
  let successor = UnixListener::bind(socket).expect("bind the poisoning successor");
  let identity = socket_identity(socket);
  (successor, identity)
}

#[cfg(not(target_os = "linux"))]
fn assert_successor_serves(socket: &Path, identity: (u64, u64)) {
  assert!(
    socket.exists(),
    "the successor's live socket survived the poisoned owner's exit"
  );
  assert_eq!(
    socket_identity(socket),
    identity,
    "the file at the path is still the successor's, not a new file"
  );
  let connect = eukhe_types::platform::transport::connect_std(socket)
    .expect("the successor socket still accepts");
  drop(connect);
}

fn wait_clean_exit(child: &mut Child, budget: Duration) -> std::process::ExitStatus {
  let deadline = Instant::now() + budget;
  loop {
    if let Some(status) = child.try_wait().expect("poll child") {
      assert!(
        status.success(),
        "the exit path must end in a clean exit 0, not {status}"
      );
      return status;
    }
    assert!(Instant::now() < deadline, "the child did not exit");
    std::thread::sleep(Duration::from_millis(50));
  }
}

#[cfg(not(target_os = "linux"))]
fn spawn_supervisor(socket: &Path, agent_dir: &Path) -> Daemon {
  std::fs::create_dir_all(agent_dir).expect("agent dir");
  Daemon::spawn(
    supervisor_command(socket, agent_dir)
      .env("EUKHE_CODING_AGENT_DIR", agent_dir)
      .env_remove("EUKHE_API_KEY")
      .env(
        eukhe_daemon::socket::BIND_CAPTURE_GAP_ENV,
        BIND_CAPTURE_GAP_MS,
      ),
    socket,
  )
}

fn spawn_worker(dir: &Path, socket: &Path, supervisor_socket: &Path, token: &str) -> Daemon {
  std::fs::create_dir_all(dir.join("agent")).expect("agent dir");
  Daemon::spawn(
    daemon_command()
      .arg("worker")
      .env(eukhe_daemon::worker::WORKER_ROLE_ENV, "1")
      .env(eukhe_daemon::worker::WORKER_TOKEN_ENV, token)
      .env(
        eukhe_daemon::worker::WORKER_ACTIVE_SESSION_ID_ENV,
        "poisoned-capture",
      )
      .env(eukhe_daemon::worker::WORKER_SOCKET_ENV, socket)
      .env(
        eukhe_daemon::worker::WORKER_SUPERVISOR_SOCKET_ENV,
        supervisor_socket,
      )
      .env(
        eukhe_daemon::worker::WORKER_RECOVERY_JOURNAL_ENV,
        dir.join("recovery.jsonl"),
      )
      .env("EUKHE_CODING_AGENT_DIR", dir.join("agent"))
      .env(
        eukhe_daemon::socket::BIND_CAPTURE_GAP_ENV,
        BIND_CAPTURE_GAP_MS,
      )
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null()),
    socket,
  )
}

fn spawn_rejecting_supervisor(socket: &Path) {
  let listener = UnixListener::bind(socket).expect("bind the rejecting supervisor");
  std::thread::spawn(move || {
    let (stream, _) = listener.accept().expect("accept the registration");
    let mut write_half = stream.try_clone().expect("clone the registration");
    let _ = write_half.write_all(br#"{"type":"daemon_hello"}"#);
    let _ = write_half.write_all(b"\n");
    let _ = write_half.flush();
    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    reader
      .read_line(&mut line)
      .expect("read the worker registration");
    let request_id = serde_json::from_str::<Value>(&line)
      .expect("registration envelope")
      .get("id")
      .and_then(Value::as_str)
      .expect("registration id")
      .to_string();
    let rejection = json!({
        "id": request_id,
        "success": false,
        "error": "Unknown session worker: the supervisor holds no descriptor for this identity",
    });
    let _ = write_half.write_all(format!("{rejection}\n").as_bytes());
    let _ = write_half.flush();
  });
}

#[cfg(not(target_os = "linux"))]
fn supervisor_hello_line(socket: &Path) -> Value {
  let stream = eukhe_types::platform::transport::connect_std(socket)
    .expect("connect the supervisor aside socket");
  stream
    .set_read_timeout(Some(Duration::from_millis(100)))
    .expect("set timeout");
  let mut reader = BufReader::new(stream);
  let deadline = Instant::now() + Duration::from_secs(15);
  let mut line = String::new();
  loop {
    assert!(
      Instant::now() < deadline,
      "the poisoned supervisor never served its hello"
    );
    match reader.read_line(&mut line) {
      Ok(0) | Err(_) => {
        line.clear();
        std::thread::sleep(Duration::from_millis(20));
      }
      Ok(_) => return serde_json::from_str(&line).expect("hello line"),
    }
  }
}

#[cfg(not(target_os = "linux"))]
#[path = "support/worker_frames.rs"]
mod worker_frames;
#[cfg(not(target_os = "linux"))]
type WorkerClient = worker_frames::WorkerClient<20>;

#[cfg(not(target_os = "linux"))]
impl WorkerClient {
  fn connect(socket: &Path, token: &str) -> Self {
    let stream = eukhe_types::platform::transport::connect_std(socket)
      .expect("connect the worker aside socket");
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
          "supervisorGeneration": "sup:poisoned-capture",
          "supervisorPid": 1,
          "supervisorSocketPath": "/nonexistent/supervisor.sock",
      }),
    );
    assert_eq!(auth["success"], true, "worker auth failed: {auth}");
    client
  }

  fn request(&mut self, command_type: &str, payload: &Value) -> Value {
    let request_id = format!("req-{command_type}");
    self.send_frame(
      &json!({
          "kind": "command",
          "requestId": request_id,
          "commandType": command_type,
      }),
      payload,
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
      assert!(Instant::now() < deadline, "no response for {command_type}");
      let (header, body) = self.read_frame();
      if header["outboundType"].as_str() == Some("response")
        && header["requestId"].as_str() == Some(&request_id)
      {
        return serde_json::from_slice(&body).expect("response body");
      }
    }
  }
}

#[cfg(not(target_os = "linux"))]
#[test]
fn a_poisoned_workers_shutdown_exit_spares_the_successors_live_socket() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("worker.sock");
  let mut worker = spawn_worker(
    dir.path(),
    &socket,
    &dir.path().join("absent-supervisor.sock"),
    "poisoned-shutdown-token",
  );
  wait_socket_file(&socket, Duration::from_secs(15));
  let aside = rename_bound_socket_aside(&socket);
  let (_successor, successor_identity) = bind_poisoning_successor(&socket);
  let mut client = WorkerClient::connect(&aside, "poisoned-shutdown-token");
  let shutdown = client.request("shutdown", &json!({}));
  assert_eq!(shutdown["success"], true, "shutdown failed: {shutdown}");
  wait_clean_exit(&mut worker.child, Duration::from_secs(10));
  assert_successor_serves(&socket, successor_identity);
}

#[cfg(not(target_os = "linux"))]
#[test]
fn a_poisoned_supervisors_drain_spares_the_successors_live_socket() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let agent_dir = dir.path().join("agent");
  let mut daemon = spawn_supervisor(&socket, &agent_dir);
  wait_socket_file(&socket, Duration::from_secs(15));
  let aside = rename_bound_socket_aside(&socket);
  let (_successor, successor_identity) = bind_poisoning_successor(&socket);
  let hello = supervisor_hello_line(&aside);
  assert_eq!(hello["type"], "daemon_hello", "supervisor hello: {hello}");
  let _ = Command::new("kill")
    .arg("-TERM")
    .arg(daemon.child.id().to_string())
    .status()
    .expect("SIGTERM the supervisor");
  wait_clean_exit(&mut daemon.child, Duration::from_secs(10));
  assert_successor_serves(&socket, successor_identity);
}

#[cfg(target_os = "linux")]
#[test]
fn a_refused_registrations_exit_leaves_no_endpoint_of_the_worker() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("worker.sock");
  let supervisor_socket = dir.path().join("rejecting-supervisor.sock");
  spawn_rejecting_supervisor(&supervisor_socket);
  let mut worker = spawn_worker(
    dir.path(),
    &socket,
    &supervisor_socket,
    "refused-registration-token",
  );
  wait_socket_file(&socket, Duration::from_secs(15));
  wait_clean_exit(&mut worker.child, Duration::from_secs(10));
  assert!(
    !eukhe_types::platform::endpoints::endpoint_exists(&socket),
    "the refused worker's endpoint is closed, not left listening"
  );
  assert!(
    !eukhe_types::platform::transport::record_path(&socket).exists(),
    "the refused worker's pid record is removed"
  );
}

#[cfg(not(target_os = "linux"))]
#[test]
fn a_refused_registrations_exit_preserves_its_dead_file_off_linux() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("worker.sock");
  let supervisor_socket = dir.path().join("rejecting-supervisor.sock");
  spawn_rejecting_supervisor(&supervisor_socket);
  let mut worker = spawn_worker(
    dir.path(),
    &socket,
    &supervisor_socket,
    "refused-registration-token",
  );
  wait_socket_file(&socket, Duration::from_secs(15));
  wait_clean_exit(&mut worker.child, Duration::from_secs(10));
  assert!(
    socket.exists(),
    "off Linux the refusal exit never claims the dead file from the probe alone"
  );
}

#[cfg(not(target_os = "linux"))]
#[test]
fn a_refused_registrations_exit_spares_the_poisoning_successor() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("worker.sock");
  let supervisor_socket = dir.path().join("rejecting-supervisor.sock");
  spawn_rejecting_supervisor(&supervisor_socket);
  let mut worker = spawn_worker(
    dir.path(),
    &socket,
    &supervisor_socket,
    "refused-poisoned-token",
  );
  wait_socket_file(&socket, Duration::from_secs(15));
  let _aside = rename_bound_socket_aside(&socket);
  let (_successor, successor_identity) = bind_poisoning_successor(&socket);
  wait_clean_exit(&mut worker.child, Duration::from_secs(10));
  assert_successor_serves(&socket, successor_identity);
}
