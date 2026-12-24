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
use std::os::unix::net::UnixListener;
#[cfg(not(target_os = "linux"))]
use std::path::PathBuf;
#[cfg(not(target_os = "linux"))]
use std::process::Command;

#[cfg(not(target_os = "linux"))]
fn socket_identity(path: &Path) -> (u64, u64) {
  let metadata = std::fs::symlink_metadata(path).expect("stat socket file");
  (metadata.dev(), metadata.ino())
}

#[cfg(not(target_os = "linux"))]
fn bind_replacement_at(socket: &Path, original_identity: (u64, u64)) -> (UnixListener, (u64, u64)) {
  let aside: PathBuf = socket.parent().expect("socket parent").join(format!(
    "{}.replaced-aside",
    socket
      .file_name()
      .expect("socket file name")
      .to_string_lossy()
  ));
  std::fs::rename(socket, &aside).expect("rename the original socket file aside");
  let replacement = UnixListener::bind(socket).expect("bind the replacement socket");
  let identity = socket_identity(socket);
  assert_ne!(
    identity, original_identity,
    "the replacement must be a different file than the one the daemon bound"
  );
  (replacement, identity)
}

#[cfg(not(target_os = "linux"))]
fn assert_replacement_serves(socket: &Path, identity: (u64, u64)) {
  assert!(
    socket.exists(),
    "the replacement socket file survived the old owner's exit"
  );
  assert_eq!(
    socket_identity(socket),
    identity,
    "the file at the path is still the replacement's, not a new file"
  );
  let connect = eukhe_types::platform::transport::connect_std(socket)
    .expect("the replacement socket still accepts");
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
  Daemon::spawn_listening(
    supervisor_command(socket, agent_dir)
      .env("EUKHE_CODING_AGENT_DIR", agent_dir)
      .env_remove("EUKHE_API_KEY"),
    socket,
    Duration::from_secs(15),
  )
}

fn spawn_worker(dir: &Path, socket: &Path, token: &str, lost_window_ms: Option<&str>) -> Daemon {
  std::fs::create_dir_all(dir.join("agent")).expect("agent dir");
  let mut command = daemon_command();
  command
    .arg("worker")
    .env(eukhe_daemon::worker::WORKER_ROLE_ENV, "1")
    .env(eukhe_daemon::worker::WORKER_TOKEN_ENV, token)
    .env(
      eukhe_daemon::worker::WORKER_ACTIVE_SESSION_ID_ENV,
      "socket-identity-guard",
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
    .env("EUKHE_CODING_AGENT_DIR", dir.join("agent"))
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  if let Some(window) = lost_window_ms {
    command.env(
      eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
      window,
    );
  }
  Daemon::spawn(&mut command, socket)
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
          "supervisorGeneration": "sup:socket-identity-guard",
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
fn orphan_exit_never_unlinks_a_replacement_bound_on_the_worker_path() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("worker.sock");
  let mut worker = spawn_worker(dir.path(), &socket, "orphan-guard-token", Some("0"));
  wait_socket_file(&socket, Duration::from_secs(15));
  let original = socket_identity(&socket);
  let (_replacement, replacement_identity) = bind_replacement_at(&socket, original);
  assert!(
    worker.child.try_wait().expect("poll worker").is_none(),
    "the replacement must be bound before the orphan exit fires"
  );
  wait_clean_exit(&mut worker.child, Duration::from_secs(15));
  assert_replacement_serves(&socket, replacement_identity);
}

#[cfg(target_os = "linux")]
#[test]
fn routed_shutdown_removes_the_workers_own_socket_file() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("worker.sock");
  let mut worker = spawn_worker(dir.path(), &socket, "shutdown-guard-token", Some("15000"));
  wait_socket_file(&socket, Duration::from_secs(15));
  let mut client = WorkerClient::connect(&socket, "shutdown-guard-token");
  let shutdown = client.request("shutdown", &json!({}));
  assert_eq!(shutdown["success"], true, "shutdown failed: {shutdown}");
  assert!(
    !eukhe_types::platform::endpoints::endpoint_exists(&socket),
    "the worker's own endpoint is closed by the time its reply lands"
  );
  assert!(
    !eukhe_types::platform::transport::record_path(&socket).exists(),
    "the worker's pid record is gone by the time its reply lands"
  );
  wait_clean_exit(&mut worker.child, Duration::from_secs(10));
}

#[cfg(not(target_os = "linux"))]
#[test]
fn routed_shutdown_never_unlinks_a_replacement_bound_on_the_worker_path() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("worker.sock");
  let mut worker = spawn_worker(dir.path(), &socket, "shutdown-guard-token", Some("15000"));
  wait_socket_file(&socket, Duration::from_secs(15));
  let mut client = WorkerClient::connect(&socket, "shutdown-guard-token");
  let original = socket_identity(&socket);
  let (_replacement, replacement_identity) = bind_replacement_at(&socket, original);
  assert!(
    worker.child.try_wait().expect("poll worker").is_none(),
    "the replacement must be bound before the shutdown exit fires"
  );
  let shutdown = client.request("shutdown", &json!({}));
  assert_eq!(shutdown["success"], true, "shutdown failed: {shutdown}");
  wait_clean_exit(&mut worker.child, Duration::from_secs(10));
  assert_replacement_serves(&socket, replacement_identity);
}

#[cfg(not(target_os = "linux"))]
#[test]
fn a_drained_supervisor_never_unlinks_a_replaced_socket_file() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let agent_dir = dir.path().join("agent");
  let mut daemon = spawn_supervisor(&socket, &agent_dir);
  let original = socket_identity(&socket);
  let (_replacement, replacement_identity) = bind_replacement_at(&socket, original);
  assert!(
    daemon.child.try_wait().expect("poll supervisor").is_none(),
    "the replacement must be bound before the supervisor's exit"
  );
  let _ = Command::new("kill")
    .arg("-TERM")
    .arg(daemon.child.id().to_string())
    .status()
    .expect("SIGTERM the supervisor");
  wait_clean_exit(&mut daemon.child, Duration::from_secs(10));
  assert_replacement_serves(&socket, replacement_identity);
}
