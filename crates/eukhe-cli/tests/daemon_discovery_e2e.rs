#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]

use eukhe_types::platform::transport::connect_std;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

#[path = "../../eukhe-daemon/tests/support/process.rs"]
mod process;
use process::Daemon;

const SCRUB_ENV: [&str; 10] = [
  "EUKHE_DAEMON_SOCKET",
  "EUKHE_INTERNAL_DAEMON_WORKER",
  "EUKHE_INTERNAL_DAEMON_WORKER_TOKEN",
  "EUKHE_INTERNAL_DAEMON_WORKER_ACTIVE_SESSION_ID",
  "EUKHE_INTERNAL_DAEMON_WORKER_INSTANCE_ID",
  "EUKHE_INTERNAL_DAEMON_WORKER_RECOVERY_JOURNAL",
  "EUKHE_INTERNAL_DAEMON_SUPERVISOR_SOCKET",
  "EUKHE_INTERNAL_ORPHAN_PROCESS_JOURNAL",
  "EUKHE_INTERNAL_SESSION_LEASES",
  "EUKHE_INTERNAL_SESSION_LEASE_OWNER_ID",
];

const LAUNCHER_CLIENT_SOCKET_ENV: &str = "EUKHE_TEST_LAUNCHER_CLIENT_SOCKET";

fn cli_binary() -> PathBuf {
  PathBuf::from(env!("CARGO_BIN_EXE_eukhe"))
}

fn spawn_daemon(socket: &Path, agent_dir: &Path, tmp_dir: &Path) -> Daemon {
  std::fs::create_dir_all(agent_dir).expect("agent dir");
  std::fs::create_dir_all(tmp_dir).expect("tmp dir");
  let mut command = Command::new(cli_binary());
  command
    .args(["--mode", "daemon", "--daemon-socket"])
    .arg(socket)
    .env("EUKHE_CODING_AGENT_DIR", agent_dir)
    .env("TMPDIR", tmp_dir)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  for key in SCRUB_ENV {
    command.env_remove(key);
  }
  command.env(
    eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
    "15000",
  );
  Daemon::spawn_bound(&mut command, socket, Duration::from_secs(10))
}

fn run_cli(root: &Path, args: &[&str]) -> Output {
  let agent_dir = root.join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  let mut command = Command::new(cli_binary());
  command
    .args(args)
    .env("EUKHE_CODING_AGENT_DIR", &agent_dir)
    .env("TMPDIR", root)
    .stdin(Stdio::null());
  for key in SCRUB_ENV {
    command.env_remove(key);
  }
  command.output().expect("spawn CLI binary")
}

#[test]
fn interactive_launcher_detaches_supervisor_from_client_session() {
  use std::io::{BufRead as _, BufReader};

  let fixture = tempfile::tempdir().expect("fixture");
  let agent_dir = fixture.path().join("agent");
  let tmp_dir = fixture.path().join("tmp");
  let socket = fixture.path().join("launched.sock");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  std::fs::create_dir_all(&tmp_dir).expect("tmp dir");
  let _daemon = DetachedDaemon {
    socket: socket.clone(),
  };

  let mut client = Command::new(std::env::current_exe().expect("test binary"));
  client
    .arg("--exact")
    .arg("launcher_client_child_mode")
    .current_dir(fixture.path())
    .env(LAUNCHER_CLIENT_SOCKET_ENV, &socket)
    .env("EUKHE_CODING_AGENT_DIR", &agent_dir)
    .env("TMPDIR", &tmp_dir)
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
  for key in SCRUB_ENV {
    client.env_remove(key);
  }
  client.env(
    eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
    "15000",
  );
  let client = client.output().expect("spawn launcher client");
  assert!(
    client.status.success(),
    "the launcher client failed: {}{}",
    String::from_utf8_lossy(&client.stdout),
    String::from_utf8_lossy(&client.stderr),
  );

  let stream = connect_std(&socket).expect("daemon socket");
  let mut hello = String::new();
  BufReader::new(stream)
    .read_line(&mut hello)
    .expect("read daemon hello");
  let hello: Value = serde_json::from_str(&hello).expect("parse daemon hello");
  let pid = hello["supervisorPid"].as_i64().expect("supervisor pid") as i32;
  let supervisor = nix::unistd::Pid::from_raw(pid);
  assert_eq!(
    nix::unistd::getsid(Some(supervisor)),
    Ok(supervisor),
    "daemon owns its session"
  );
  assert_ne!(
    nix::unistd::getsid(None),
    Ok(supervisor),
    "daemon must not share the launching client's terminal session"
  );
  assert!(connect_std(&socket).is_ok(), "daemon remains available");
}

#[test]
fn launcher_client_child_mode() {
  let Some(socket) = std::env::var_os(LAUNCHER_CLIENT_SOCKET_ENV) else {
    return;
  };
  let socket = PathBuf::from(socket);
  let spawn_cwd = std::env::current_dir().expect("cwd");
  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .expect("runtime");
  runtime
    .block_on(eukhe_cli::ensure_daemon_running_with(
      &cli_binary(),
      eukhe_client::daemon_build::Build::THIS,
      &socket,
      &spawn_cwd,
      eukhe_client::daemon_build::Caller::Interactive,
    ))
    .expect("launch supervisor");
}

struct DetachedDaemon {
  socket: PathBuf,
}

impl Drop for DetachedDaemon {
  fn drop(&mut self) {
    let Some(pid) = run_shutdown_on_socket(&self.socket) else {
      return;
    };
    if socket_stops_accepting(&self.socket, Duration::from_secs(10)) {
      return;
    }
    let pid = nix::unistd::Pid::from_raw(pid);
    let _ = nix::sys::signal::killpg(pid, nix::sys::signal::Signal::SIGKILL);
    let _ = nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGKILL);
    socket_stops_accepting(&self.socket, Duration::from_secs(5));
  }
}

fn run_shutdown_on_socket(socket: &Path) -> Option<i32> {
  use std::io::{BufRead as _, BufReader, Write as _};
  let mut stream = connect_std(socket).ok()?;
  stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
  let mut hello = String::new();
  BufReader::new(stream.try_clone().ok()?)
    .read_line(&mut hello)
    .ok()?;
  let pid = serde_json::from_str::<Value>(&hello)
    .ok()?
    .get("supervisorPid")?
    .as_i64()? as i32;
  let command = serde_json::json!({
      "type": "command", "id": "test-cleanup",
      "protocol": { "name": "eukhe.daemon", "version": eukhe_types::daemon::DAEMON_PROTOCOL_VERSION },
      "command": { "type": "shutdown", "force": true }
  });
  let _ = writeln!(stream, "{command}");
  Some(pid)
}

fn socket_stops_accepting(socket: &Path, bound: Duration) -> bool {
  let deadline = Instant::now() + bound;
  while connect_std(socket).is_ok() {
    if Instant::now() > deadline {
      return false;
    }
    std::thread::sleep(Duration::from_millis(50));
  }
  true
}

fn stdout(output: &Output) -> String {
  String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
  String::from_utf8_lossy(&output.stderr).into_owned()
}

fn reported_socket_paths(report: &Value) -> Vec<String> {
  ["stopped", "failed", "reaped", "skipped"]
    .iter()
    .flat_map(|key| {
      report
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    })
    .filter_map(|row| {
      row
        .get("socketPath")
        .and_then(Value::as_str)
        .map(str::to_string)
    })
    .collect()
}

#[test]
fn doctor_lists_and_then_reaps_an_idle_root_owned_daemon() {
  let fixture = tempfile::tempdir().expect("fixture");
  let agent_dir = fixture.path().join("agent");
  let socket = agent_dir.join("daemon.sock");
  let mut daemon = spawn_daemon(&socket, &agent_dir, &fixture.path().join("tmp"));

  let inspect = run_cli(fixture.path(), &["doctor"]);
  assert_eq!(inspect.status.code(), Some(0), "{}", stderr(&inspect));
  let table = stdout(&inspect);
  let header = table.split('\n').next().unwrap_or_default();
  assert_eq!(
    header.split_whitespace().collect::<Vec<_>>(),
    ["socket", "pid", "version", "status", "sessions", "uptime"],
    "table header mismatch: {table}"
  );
  assert!(
    table.contains(&*socket.to_string_lossy()),
    "table must list the fixture daemon: {table}"
  );
  assert!(
    !table.contains("* default background service"),
    "a non-default socket must not carry the default footnote: {table}"
  );
  assert!(
    connect_std(&socket).is_ok(),
    "doctor (inspect) must leave the daemon listening"
  );
  assert!(daemon.child.try_wait().expect("wait").is_none());

  let fix = run_cli(fixture.path(), &["doctor", "--fix", "--json"]);
  assert_eq!(fix.status.code(), Some(0), "{}", stderr(&fix));
  let report: Value = serde_json::from_str(&stdout(&fix)).expect("reap json report");
  let reaped = report
    .get("reaped")
    .and_then(Value::as_array)
    .expect("reaped rows");
  assert_eq!(reaped.len(), 1, "reap report: {}", stdout(&fix));
  assert_eq!(
    reaped[0].get("socketPath").and_then(Value::as_str),
    Some(socket.to_string_lossy().as_ref())
  );
  let action = reaped[0]
    .get("action")
    .and_then(Value::as_str)
    .expect("action");
  assert!(
    action.starts_with("stopped idle background service"),
    "reap action: {action}"
  );
  assert!(
    report
      .get("skipped")
      .and_then(Value::as_array)
      .is_none_or(Vec::is_empty),
    "skipped rows: {}",
    stdout(&fix)
  );
  wait_until_stopped(&socket, &mut daemon);
}

#[test]
fn shutdown_without_force_requires_confirmation_and_harms_nothing() {
  let fixture = tempfile::tempdir().expect("fixture");
  let agent_dir = fixture.path().join("agent");
  let socket = agent_dir.join("daemon.sock");
  let mut daemon = spawn_daemon(&socket, &agent_dir, &fixture.path().join("tmp"));

  let tty_error = run_cli(fixture.path(), &["shutdown"]);
  assert_eq!(tty_error.status.code(), Some(2));
  assert!(
    stderr(&tty_error).contains(
      "Shutdown requires confirmation in an interactive terminal. Use \"eukhe shutdown --force\"."
    ),
    "router error mismatch: {}{}",
    stdout(&tty_error),
    stderr(&tty_error)
  );
  assert!(connect_std(&socket).is_ok());

  let json_error = run_cli(fixture.path(), &["shutdown", "--json"]);
  assert_eq!(json_error.status.code(), Some(2));
  assert_eq!(
    stdout(&json_error),
    "",
    "a failed --json run prints no stdout"
  );
  let report: Value =
    serde_json::from_str(stderr(&json_error).trim()).expect("one JSON error document");
  assert_eq!(report["status"], "action_required", "report: {report}");
  assert_eq!(
    report["reason"], "confirmation_required",
    "report: {report}"
  );
  assert!(
    report["message"]
      .as_str()
      .is_some_and(|message| message.contains("--force")),
    "report: {report}"
  );

  assert!(connect_std(&socket).is_ok());
  assert!(daemon.child.try_wait().expect("wait").is_none());
}

#[test]
fn discovery_and_shutdown_from_another_root_leave_a_foreign_daemon_alive() {
  let fixture_a = tempfile::tempdir().expect("fixture A");
  let fixture_b = tempfile::tempdir().expect("fixture B");
  let agent_a = fixture_a.path().join("agent");
  let socket_a = agent_a.join("daemon.sock");
  let mut daemon = spawn_daemon(&socket_a, &agent_a, &fixture_a.path().join("tmp"));

  let status = run_cli(fixture_b.path(), &["status", "--json"]);
  assert_eq!(
    status.status.code(),
    Some(0),
    "status stderr: {}",
    stderr(&status)
  );
  assert_eq!(stdout(&status).trim(), "[]");

  let shutdown = run_cli(fixture_b.path(), &["shutdown", "--force", "--json"]);
  assert_eq!(
    shutdown.status.code(),
    Some(0),
    "shutdown stdout: {} stderr: {}",
    stdout(&shutdown),
    stderr(&shutdown)
  );
  let report: Value = serde_json::from_str(&stdout(&shutdown)).expect("shutdown json report");
  assert!(
    reported_socket_paths(&report).is_empty(),
    "shutdown from root B must not report any daemon: {}",
    stdout(&shutdown)
  );

  assert!(
    connect_std(&socket_a).is_ok(),
    "foreign daemon socket must still accept connections"
  );
  assert!(
    daemon.child.try_wait().expect("wait on daemon").is_none(),
    "foreign daemon process must still be running"
  );

  let shutdown = run_cli(fixture_a.path(), &["shutdown", "--force", "--json"]);
  assert_eq!(
    shutdown.status.code(),
    Some(0),
    "shutdown stdout: {} stderr: {}",
    stdout(&shutdown),
    stderr(&shutdown)
  );
  let report: Value = serde_json::from_str(&stdout(&shutdown)).expect("shutdown json report");
  let paths = reported_socket_paths(&report);
  assert_eq!(paths, vec![socket_a.to_string_lossy().to_string()]);
  assert!(
    report
      .get("failed")
      .and_then(Value::as_array)
      .is_none_or(Vec::is_empty),
    "stopping the root-owned daemon must not fail: {}",
    stdout(&shutdown)
  );

  wait_until_stopped(&socket_a, &mut daemon);
}

fn run_cli_scoped(fixture: &Path, scope: &[(&str, &Path)], args: &[&str]) -> Output {
  let mut command = Command::new(cli_binary());
  command
    .args(args)
    .env("HOME", fixture.join("home"))
    .env("TMPDIR", fixture.join("tmp"))
    .env_remove("EUKHE_CODING_AGENT_DIR")
    .stdin(Stdio::null());
  for key in SCRUB_ENV {
    command.env_remove(key);
  }
  for (key, value) in scope {
    command.env(key, value);
  }
  command.output().expect("spawn CLI binary")
}

fn force_shutdown_paths(output: &Output) -> Vec<String> {
  assert_eq!(
    output.status.code(),
    Some(0),
    "shutdown stdout: {} stderr: {}",
    stdout(output),
    stderr(output)
  );
  let report: Value = serde_json::from_str(&stdout(output)).expect("shutdown json report");
  assert!(
    report
      .get("failed")
      .and_then(Value::as_array)
      .is_none_or(Vec::is_empty),
    "shutdown must not fail: {report}"
  );
  reported_socket_paths(&report)
}

#[test]
fn a_scoped_shutdown_stops_its_own_daemon_and_leaves_the_default_one_running() {
  use std::os::unix::fs::PermissionsExt;

  let fixture = tempfile::tempdir().expect("fixture");
  let root = fixture.path();
  let tmp = root.join("tmp");
  std::fs::create_dir_all(&tmp).expect("tmp dir");
  let default_dir = root.join("home/.eukhe/run");
  std::fs::create_dir_all(&default_dir).expect("default socket dir");
  std::fs::set_permissions(&default_dir, std::fs::Permissions::from_mode(0o700))
    .expect("default socket dir mode");
  let default_socket = default_dir.join("daemon.sock");
  let mut default_daemon = spawn_daemon(&default_socket, &root.join("home/.eukhe"), &tmp);
  let assert_default_running = |default_daemon: &mut Daemon, after: &str| {
    assert!(
      connect_std(&default_socket).is_ok(),
      "{after}: the default daemon must still accept connections"
    );
    assert!(
      default_daemon.child.try_wait().expect("wait").is_none(),
      "{after}: the default daemon process must still run"
    );
  };

  let env_agent = root.join("env/agent");
  let env_socket = root.join("env/daemon.sock");
  let mut env_daemon = spawn_daemon(&env_socket, &env_agent, &tmp);
  let env_scope = [
    ("EUKHE_DAEMON_SOCKET", env_socket.as_path()),
    ("EUKHE_CODING_AGENT_DIR", env_agent.as_path()),
  ];
  let status = run_cli_scoped(root, &env_scope, &["status", "--json"]);
  assert_eq!(status.status.code(), Some(0), "{}", stderr(&status));
  let listed: Vec<String> = serde_json::from_str::<Vec<Value>>(&stdout(&status))
    .expect("status json")
    .iter()
    .filter_map(|row| row.get("socketPath").and_then(Value::as_str))
    .map(str::to_string)
    .collect();
  assert_eq!(listed, vec![env_socket.to_string_lossy().to_string()]);
  let shutdown = run_cli_scoped(root, &env_scope, &["shutdown", "--force", "--json"]);
  assert_eq!(
    force_shutdown_paths(&shutdown),
    vec![env_socket.to_string_lossy().to_string()]
  );
  wait_until_stopped(&env_socket, &mut env_daemon);
  assert_default_running(&mut default_daemon, "env-scoped shutdown");

  let agent_only = root.join("agent-only");
  let agent_only_socket = agent_only.join("daemon.sock");
  let mut agent_only_daemon = spawn_daemon(&agent_only_socket, &agent_only, &tmp);
  let shutdown = run_cli_scoped(
    root,
    &[("EUKHE_CODING_AGENT_DIR", agent_only.as_path())],
    &["shutdown", "--force", "--json"],
  );
  assert_eq!(
    force_shutdown_paths(&shutdown),
    vec![agent_only_socket.to_string_lossy().to_string()]
  );
  wait_until_stopped(&agent_only_socket, &mut agent_only_daemon);
  assert_default_running(&mut default_daemon, "agent-dir-scoped shutdown");

  let flag_socket = root.join("flag.sock");
  let mut flag_daemon = spawn_daemon(&flag_socket, &root.join("flag-agent"), &tmp);
  let flag = flag_socket.to_string_lossy().to_string();
  let shutdown = run_cli_scoped(
    root,
    &[],
    &["shutdown", "--force", "--json", "--daemon-socket", &flag],
  );
  assert_eq!(force_shutdown_paths(&shutdown), vec![flag]);
  wait_until_stopped(&flag_socket, &mut flag_daemon);
  assert_default_running(&mut default_daemon, "flag-scoped shutdown");

  let shutdown = run_cli_scoped(root, &[], &["shutdown", "--force", "--json"]);
  assert_eq!(
    force_shutdown_paths(&shutdown),
    vec![default_socket.to_string_lossy().to_string()]
  );
  wait_until_stopped(&default_socket, &mut default_daemon);
}

fn wait_until_stopped(socket: &Path, daemon: &mut Daemon) {
  let deadline = Instant::now() + Duration::from_secs(10);
  while connect_std(socket).is_ok() && Instant::now() < deadline {
    std::thread::sleep(Duration::from_millis(50));
  }
  assert!(
    connect_std(socket).is_err(),
    "daemon must stop listening: {}",
    socket.display()
  );
  let deadline = Instant::now() + Duration::from_secs(10);
  while daemon.child.try_wait().expect("wait on daemon").is_none() && Instant::now() < deadline {
    std::thread::sleep(Duration::from_millis(50));
  }
  assert!(
    daemon.child.try_wait().expect("wait on daemon").is_some(),
    "daemon process must exit: {}",
    socket.display()
  );
}
