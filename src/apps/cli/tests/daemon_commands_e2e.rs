#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

#[path = "support/eukhe.rs"]
mod eukhe;
#[path = "../../../runtime/daemon/tests/support/process.rs"]
mod process;
use eukhe::eukhe_env;
use process::Daemon;

const SCRUB_ENV: [&str; 10] = [
  "EUKHE_INTERNAL_DAEMON_WORKER",
  "EUKHE_INTERNAL_DAEMON_WORKER_TOKEN",
  "EUKHE_INTERNAL_DAEMON_WORKER_ACTIVE_SESSION_ID",
  "EUKHE_INTERNAL_DAEMON_WORKER_INSTANCE_ID",
  "EUKHE_INTERNAL_DAEMON_WORKER_RECOVERY_JOURNAL",
  "EUKHE_INTERNAL_DAEMON_SUPERVISOR_SOCKET",
  "EUKHE_INTERNAL_ORPHAN_PROCESS_JOURNAL",
  "EUKHE_INTERNAL_SESSION_LEASES",
  "EUKHE_INTERNAL_SESSION_LEASE_OWNER_ID",
  "EUKHE_PACKAGE_DIR",
];

fn daemon_binary() -> PathBuf {
  let profile_dir = Path::new(env!("CARGO_BIN_EXE_eukhe"))
    .parent()
    .expect("profile directory of the eukhe binary")
    .to_path_buf();
  let daemon = profile_dir.join("eukhe-daemon");
  assert!(
    daemon.exists(),
    "eukhe-daemon binary not found at {}; run `cargo build -p eukhe-daemon` \
         (or the workspace gate `cargo test --workspace`) first",
    daemon.display()
  );
  daemon
}

fn ts_binary() -> Option<PathBuf> {
  let path = PathBuf::from(std::env::var_os("EUKHE_TS_BINARY")?);
  path.exists().then_some(path)
}

fn spawn_daemon(binary: &Path, socket: &Path, agent_dir: &Path) -> Daemon {
  let mut command = Command::new(binary);
  eukhe_env(&mut command)
    .arg("supervisor")
    .arg("--socket")
    .arg(socket)
    .arg("--agent-dir")
    .arg(agent_dir)
    .env("EUKHE_CODING_AGENT_DIR", agent_dir)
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

struct Wire {
  reader: BufReader<UnixStream>,
  writer: UnixStream,
}

impl Wire {
  fn connect(socket: &Path) -> (Self, Value) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let stream = loop {
      match eukhe_platform::transport::connect_std(socket) {
        Ok(stream) => break stream,
        Err(_) if Instant::now() < deadline => {
          std::thread::sleep(Duration::from_millis(20));
        }
        Err(error) => panic!("connect daemon: {error}"),
      }
    };
    let writer = stream.try_clone().expect("clone socket");
    let mut wire = Wire {
      reader: BufReader::new(stream),
      writer,
    };
    let hello = wire.read_line();
    (wire, hello)
  }

  fn send_command(&mut self, id: &str, command: &Value) {
    let envelope = json!({
        "type": "command",
        "id": id,
        "protocol": { "name": "eukhe.daemon", "version": 7 },
        "command": command,
    });
    let mut line = serde_json::to_string(&envelope).expect("serialize command");
    line.push('\n');
    self.writer.write_all(line.as_bytes()).expect("send");
    self.writer.flush().expect("flush");
  }

  fn read_line(&mut self) -> Value {
    let mut line = String::new();
    let deadline = Instant::now() + Duration::from_mins(1);
    self
      .reader
      .get_mut()
      .set_read_timeout(Some(Duration::from_millis(100)))
      .expect("set timeout");
    loop {
      match self.reader.read_line(&mut line) {
        Ok(0) => panic!("daemon closed the connection"),
        Ok(_) if line.trim().is_empty() => line.clear(),
        Ok(_) => return serde_json::from_str(line.trim()).expect("parse daemon line"),
        Err(_) if Instant::now() < deadline => {}
        Err(error) => panic!("timed out waiting for daemon line: {error}"),
      }
    }
  }

  fn request(&mut self, id: &str, command: &Value) -> Value {
    self.send_command(id, command);
    loop {
      let line = self.read_line();
      if line.get("id").and_then(Value::as_str) == Some(id) {
        return line;
      }
    }
  }
}

fn create_session(
  wire: &mut Wire,
  id: &str,
  name: &str,
  cwd: &Path,
  session_dir: &Path,
  script: Option<&Path>,
) -> String {
  let mut config = json!({
      "cwd": cwd.to_string_lossy(),
      "sessionDir": session_dir.to_string_lossy(),
  });
  if let Some(script) = script {
    config["script"] = json!(script.to_string_lossy());
  }
  let response = wire.request(
    id,
    &json!({ "type": "create", "name": name, "config": config }),
  );
  assert_eq!(response["success"], true, "create failed: {response}");
  response["data"]["activeSessionId"]
    .as_str()
    .or_else(|| response["data"]["id"].as_str())
    .expect("active session id")
    .to_string()
}

fn run_cli(binary: &Path, dir: &Path, agent_dir: &Path, args: &[&str]) -> Output {
  let mut command = Command::new(binary);
  eukhe_env(&mut command)
    .args(args)
    .current_dir(dir)
    .env("EUKHE_CODING_AGENT_DIR", agent_dir)
    .env("TMPDIR", dir);
  for key in SCRUB_ENV {
    command.env_remove(key);
  }
  command.output().expect("spawn CLI binary")
}

fn stdout(output: &Output) -> String {
  String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
  String::from_utf8_lossy(&output.stderr).into_owned()
}

fn normalize(text: &str) -> String {
  text
    .split('\n')
    .map(|line| {
      line
        .split_whitespace()
        .map(normalize_token)
        .collect::<Vec<_>>()
        .join(" ")
    })
    .collect::<Vec<_>>()
    .join("\n")
}

fn normalize_token(token: &str) -> String {
  if let Some((key, value)) = token.split_once('=') {
    return format!("{key}={}", normalize_token(value));
  }
  if let Some(stripped) = token.strip_suffix(',') {
    return format!("{},", normalize_token(stripped));
  }
  if is_hex_id(token) || is_uuid(token) || is_iso_timestamp(token) || is_local_date(token) {
    return "<timestamp>".to_string();
  }
  if is_age(token) || is_clock(token) || token == "AM" || token == "PM" {
    return "<time>".to_string();
  }
  token.to_string()
}

fn is_age(token: &str) -> bool {
  let digits = token
    .strip_suffix(['s', 'm', 'h', 'd', 'w', 'y'])
    .unwrap_or("");
  !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
}

fn is_hex_id(token: &str) -> bool {
  token.len() == 12 && token.chars().all(|c| c.is_ascii_hexdigit())
}

fn is_uuid(token: &str) -> bool {
  token.len() == 36
    && token.split('-').count() == 5
    && token
      .split('-')
      .map(str::len)
      .zip([8, 4, 4, 4, 12])
      .all(|(actual, expected)| actual == expected)
}

fn is_iso_timestamp(token: &str) -> bool {
  token.len() >= 20 && token.starts_with(|c: char| c.is_ascii_digit()) && token.contains('T')
}

fn is_local_date(token: &str) -> bool {
  let Some((month_day_year, _)) = token.split_once('/') else {
    return false;
  };
  month_day_year.chars().all(|c| c.is_ascii_digit())
}

fn is_clock(token: &str) -> bool {
  let parts: Vec<&str> = token.split(':').collect();
  parts.len() == 3
    && parts
      .iter()
      .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

#[test]
fn hex_display_id_normalizes_as_a_timestamp_even_when_it_reads_as_an_age() {
  assert_eq!(normalize_token("12345678901d"), "<timestamp>");
  assert_eq!(normalize_token("b72ad7009b11"), "<timestamp>");
  assert_eq!(normalize_token("3s"), "<time>");
  assert_eq!(normalize_token("2h"), "<time>");
  assert_eq!(normalize_token("10:34:59"), "<time>");
  assert_eq!(normalize_token("PM"), "<time>");
}

fn canonicalize(value: &Value) -> Value {
  match value {
    Value::Object(map) => {
      let mut keys: Vec<&String> = map.keys().collect();
      keys.sort();
      let mut sorted = serde_json::Map::new();
      for key in keys {
        sorted.insert(key.clone(), canonicalize(&map[key]));
      }
      Value::Object(sorted)
    }
    Value::Array(items) => Value::Array(items.iter().map(canonicalize).collect()),
    other => other.clone(),
  }
}

fn list_args<'a>(socket: &'a str, rest: &[&'a str]) -> Vec<&'a str> {
  let mut args: Vec<&'a str> = vec!["--daemon-socket", socket];
  args.extend(rest.iter().copied());
  args
}

struct CliPair {
  ts: PathBuf,
  rust: PathBuf,
  dir: PathBuf,
  agent_dir: PathBuf,
}

impl CliPair {
  fn compare(&self, failures: &mut Vec<String>, ts_args: &[&str], rs_args: &[&str], label: &str) {
    let ts_out = run_cli(&self.ts, &self.dir, &self.agent_dir, ts_args);
    let rs_out = run_cli(&self.rust, &self.dir, &self.agent_dir, rs_args);
    let ok = ts_out.status.code() == rs_out.status.code()
      && normalize(&stdout(&ts_out)) == normalize(&stdout(&rs_out))
      && normalize(&stderr(&ts_out)) == normalize(&stderr(&rs_out));
    if !ok {
      failures.push(format!(
        "{label}:\n  ts exit {:?} stdout {:?} stderr {:?}\n  rs exit {:?} stdout {:?} stderr {:?}",
        ts_out.status.code(),
        stdout(&ts_out),
        stderr(&ts_out),
        rs_out.status.code(),
        stdout(&rs_out),
        stderr(&rs_out)
      ));
    }
  }
}

#[test]
fn rust_daemon_cli_commands_end_to_end() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let sessions = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions).expect("sessions dir");
  let socket = dir.path().join("daemon.sock");
  let cli = PathBuf::from(env!("CARGO_BIN_EXE_eukhe"));
  let daemon = spawn_daemon(&daemon_binary(), &socket, &agent_dir);
  let socket_str = socket.to_string_lossy().to_string();

  let list = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["list"]),
  );
  assert_eq!(list.status.code(), Some(0));
  assert_eq!(stdout(&list), "No active agents.\n");

  let list_all = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["list", "--all"]),
  );
  assert_eq!(stdout(&list_all), "No agents.\n");

  let bogus = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["list", "--bogus"]),
  );
  assert_eq!(bogus.status.code(), Some(2));
  assert_eq!(stderr(&bogus), "Error: Unknown list option: --bogus\n");

  let bad_operand = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["state", "--json", "--bogus"]),
  );
  assert_eq!(
    bad_operand.status.code(),
    Some(2),
    "{}",
    stderr(&bad_operand)
  );
  assert_eq!(bad_operand.stdout.as_slice(), b"");
  assert_eq!(stderr(&bad_operand).lines().count(), 1);
  let document: Value = serde_json::from_slice(&bad_operand.stderr).expect("one JSON error");
  assert_eq!(document["status"], "error");
  assert_eq!(document["reason"], "invalid_arguments");
  assert_eq!(document["message"], "Unknown state operand: --bogus");

  let sessions_empty = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["sessions"]),
  );
  assert_eq!(sessions_empty.status.code(), Some(0));
  assert_eq!(stdout(&sessions_empty), "No active agents.\n");

  let sessions_all = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["sessions", "--all"]),
  );
  assert_eq!(stdout(&sessions_all), "No agents.\n");

  let sessions_bogus = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["sessions", "--bogus"]),
  );
  assert_eq!(sessions_bogus.status.code(), Some(2));
  assert_eq!(
    stderr(&sessions_bogus),
    "Error: Unknown sessions option: --bogus\n"
  );

  let script = dir.path().join("script.json");
  std::fs::write(
    &script,
    json!({ "responses": [{ "text": "hello", "delayMs": 0 }] }).to_string(),
  )
  .expect("write script");
  let (mut wire, _hello) = Wire::connect(&daemon.socket);
  let session = create_session(
    &mut wire,
    "c1",
    "parity",
    dir.path(),
    &sessions,
    Some(&script),
  );
  assert_eq!(session.len(), 12, "short active id: {session}");

  let list = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["list"]),
  );
  assert_eq!(list.status.code(), Some(0), "{}", stderr(&list));
  assert_eq!(
    normalize(&stdout(&list)),
    "name id status age model messages clients\n\
         parity <timestamp> idle <time> faux/faux-1 0 0\n",
    "table shape must match the TS golden"
  );

  let list_json = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["list", "--json"]),
  );
  let parsed: Value = serde_json::from_str(&stdout(&list_json)).expect("valid json list");
  let row = &parsed["sessions"][0];
  for key in [
    "id",
    "sessionId",
    "cwd",
    "lifecycle",
    "activity",
    "isSessionActive",
    "isStreaming",
    "isCompacting",
    "attachedClients",
    "messageCount",
    "sessionActions",
  ] {
    assert!(row.get(key).is_some(), "summary row must carry {key}");
  }

  let sessions_table = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["sessions"]),
  );
  assert_eq!(
    sessions_table.status.code(),
    Some(0),
    "{}",
    stderr(&sessions_table)
  );
  assert_eq!(
    normalize(&stdout(&sessions_table)),
    "name status activity last heard error usage\nparity idle\n",
    "sessions table shape must match the TS golden"
  );

  let sessions_json = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["sessions", "--json"]),
  );
  let parity_row = stdout(&sessions_json)
    .lines()
    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    .find(|row| row["name"] == "parity")
    .expect("the parity session row in the sessions jsonl");
  assert_eq!(parity_row["name"], "parity");

  let rename = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["rename", session.as_str(), "renamed"]),
  );
  assert_eq!(rename.status.code(), Some(0), "{}", stderr(&rename));
  assert_eq!(stdout(&rename), format!("Renamed {session} to renamed\n"));

  let stop = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["stop", session.as_str()]),
  );
  assert_eq!(stop.status.code(), Some(0), "{}", stderr(&stop));
  assert_eq!(stdout(&stop), "ok\n");

  let list = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["list"]),
  );
  assert_eq!(stdout(&list), "No active agents.\n");

  let stop_missing = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["stop", "missing-selector"]),
  );
  assert_eq!(stop_missing.status.code(), Some(1));
  assert_eq!(
    stderr(&stop_missing),
    "Error: Unknown active session: missing-selector\n"
  );

  let list_all = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["list", "--all"]),
  );
  let normalized = normalize(&stdout(&list_all));
  assert_eq!(normalized.lines().count(), 2, "saved row after kill");
  assert!(normalized.contains("<timestamp>"), "{normalized}");

  let send = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["send", session.as_str(), "hello"]),
  );
  assert_eq!(send.status.code(), Some(1));
  assert_eq!(
    stderr(&send),
    format!("Error: Unknown active session: {session}\n")
  );

  let send_wake = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &list_args(&socket_str, &["send", "renamed", "hello again"]),
  );
  assert_eq!(send_wake.status.code(), Some(0), "{}", stderr(&send_wake));
  assert_eq!(stdout(&send_wake), "Sent to renamed\n");
}

#[test]
fn list_all_allow_offline_uses_only_the_selected_session_directory() {
  let dir = tempfile::tempdir().expect("temp dir");
  let socket = dir.path().join("daemon.sock");
  let agent = dir.path().join("agent");
  let selected = dir.path().join("selected");
  let project = dir.path().canonicalize().expect("project");
  let saved = eukhe::scrub_provider_keys(&mut eukhe::eukhe_command())
    .current_dir(&project)
    .env("EUKHE_CODING_AGENT_DIR", &agent)
    .env("EUKHE_SESSION_DIR", &selected)
    .env("EUKHE_DAEMON_SOCKET", &socket)
    .env("EUKHE_FAUX_SCRIPT", r#"{"responses":[{"text":"saved"}]}"#)
    .args(["--offline", "-p", "history"])
    .output()
    .expect("save session");
  assert!(saved.status.success(), "{}", stderr(&saved));

  let mut command = eukhe::eukhe_command();
  command
    .env("EUKHE_CODING_AGENT_DIR", &agent)
    .env("EUKHE_SESSION_DIR", &selected)
    .args(["list", "--all", "--json", "--socket"])
    .arg(&socket);
  let strict = command.output().expect("strict list");
  assert_eq!(strict.status.code(), Some(1));
  assert_eq!(stdout(&strict), "");
  command.arg("--allow-offline");
  let list = |command: &mut Command| -> Value {
    let output = command.output().expect("list");
    assert!(output.status.success(), "{}", stderr(&output));
    serde_json::from_slice(&output.stdout).expect("JSON list")
  };
  let offline = list(&mut command);
  let row = &offline["sessions"][0];
  let id = row["sessionId"].as_str().expect("session id");
  assert_ne!(id, "");
  assert_eq!(row["firstMessage"], "history");
  assert_eq!(row["sessionFile"], json!(selected.join(id)));
  assert_eq!(row["cwd"], json!(project));
  assert_eq!(row["isSessionActive"], false);
  assert!(!socket.exists());
  drop(std::os::unix::net::UnixListener::bind(&socket).expect("stale socket"));
  assert_eq!(list(&mut command), offline);
  command.env("EUKHE_SESSION_DIR", agent.join("sessions"));
  assert_eq!(list(&mut command), json!({"sessions": []}));
  std::fs::remove_file(&socket).expect("remove stale socket");
  let _daemon = spawn_daemon(&daemon_binary(), &socket, &agent);
  command.env("EUKHE_SESSION_DIR", selected);
  assert_eq!(list(&mut command), offline);
}

#[test]
fn cli_connect_error_matches_ts_golden() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let missing = dir.path().join("missing.sock");
  let cli = PathBuf::from(env!("CARGO_BIN_EXE_eukhe"));
  let output = run_cli(
    &cli,
    dir.path(),
    &agent_dir,
    &[
      "--daemon-socket",
      missing.to_string_lossy().as_ref(),
      "list",
    ],
  );
  assert_eq!(output.status.code(), Some(1));
  let text = stderr(&output).trim_end().to_string();
  let expected_prefix = format!(
        "Error: Failed to connect to the Eukhe daemon: connect ENOENT {missing}. Socket: {missing}. Daemon log: ",
        missing = missing.display()
    );
  assert!(
    text.starts_with(&expected_prefix),
    "connect error text: {text}"
  );
  let recovery = "\n\nStart a session so a daemon is running, or point --daemon-socket at the running one:\n    eukhe";
  let log_detail = text
    .strip_prefix(&expected_prefix)
    .expect("daemon log detail")
    .strip_suffix(recovery)
    .expect("recovery command after the detail");
  let log_name = log_detail.rsplit('/').next().expect("daemon log file name");
  let hash_end = log_name
    .strip_prefix(&format!(
      "{}.",
      missing.file_name().unwrap().to_string_lossy()
    ))
    .and_then(|rest| rest.strip_suffix(".log."))
    .expect("daemon log basename and tail");
  assert!(
    log_detail.starts_with(agent_dir.to_string_lossy().as_ref()),
    "log under agent dir: {text}"
  );
  assert_eq!(text, format!("{expected_prefix}{log_detail}{recovery}"));
  assert_eq!(hash_end.len(), 8, "8-hex log suffix: {text}");
  assert!(
    hash_end.chars().all(|c| c.is_ascii_hexdigit()),
    "hex log suffix: {text}"
  );
}

#[test]
fn schedule_usage_errors_and_valid_invocations() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(agent_dir.join("sessions")).expect("sessions dir");
  let cli = PathBuf::from(env!("CARGO_BIN_EXE_eukhe"));
  let rotated_socket = dir.path().join("bogus.sock");
  let rotated_socket = rotated_socket.to_str().expect("socket path");

  let usage_shapes = [
    (
      vec!["schedule", "cancel"],
      "Error: Usage: eukhe schedule cancel <job>\n",
    ),
    (
      vec!["schedule", "cancel", "a", "b"],
      "Error: Usage: eukhe schedule cancel <job>\n",
    ),
    (
      vec!["schedule", "list", "--bogus-flag"],
      "Error: Usage: eukhe schedule list [--all] [agent] [--json]\n",
    ),
    (
      vec!["--daemon-socket", rotated_socket, "schedule", "list"],
      "Error: Usage: eukhe schedule list [--all] [agent] [--json]\n",
    ),
    (
      vec![
        "--daemon-socket",
        rotated_socket,
        "schedule",
        "cancel",
        "id",
      ],
      "Error: Usage: eukhe schedule cancel <job>\n",
    ),
  ];
  for (args, golden) in usage_shapes {
    let out = run_cli(&cli, dir.path(), &agent_dir, &args);
    assert_eq!(out.status.code(), Some(2), "{args:?}");
    assert_eq!(stdout(&out), "", "{args:?}");
    assert_eq!(stderr(&out), golden, "{args:?}");
  }

  let valid_shapes = [
    vec!["schedule", "list"],
    vec!["schedule", "list", "--all"],
    vec!["schedule", "list", "-a"],
    vec!["schedule", "list", "--json"],
    vec!["schedule", "list", "some-agent"],
    vec!["schedule", "cancel", "fake-id"],
    vec!["schedule", "cancel", "--json", "fake-id"],
  ];
  for args in valid_shapes {
    let out = run_cli(&cli, dir.path(), &agent_dir, &args);
    assert_eq!(out.status.code(), Some(1), "{args:?}");
    let err = stderr(&out);
    if args.contains(&"--json") {
      assert_eq!(stdout(&out), "", "{args:?}");
      let document: serde_json::Value =
        serde_json::from_str(err.trim()).expect("json error document");
      assert_eq!(document["reason"], "network_error", "{args:?}: {err}");
    } else {
      assert!(
        err.starts_with("Error: Failed to connect to the Eukhe daemon:"),
        "{args:?}: {err}"
      );
    }
  }
}

#[test]
fn ts_daemon_differential_cli_output() {
  let Some(ts) = ts_binary() else {
    eprintln!("SKIPPED: TS reference binary not found (set EUKHE_TS_BINARY)");
    return;
  };
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let sessions = agent_dir.join("sessions");
  let work = dir.path().join("work");
  std::fs::create_dir_all(&sessions).expect("sessions dir");
  std::fs::create_dir_all(&work).expect("work dir");
  std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent_dir);
  std::env::set_var("TMPDIR", dir.path());
  let socket = eukhe_platform::daemon_socket::default_daemon_socket_path();
  assert!(socket.starts_with(&agent_dir), "{}", socket.display());
  std::fs::create_dir_all(socket.parent().expect("socket parent")).expect("socket parent dir");
  let mut daemon_command = Command::new(&ts);
  daemon_command
    .arg("--mode")
    .arg("daemon")
    .arg("--daemon-socket")
    .arg(&socket)
    .current_dir(&work)
    .env("EUKHE_CODING_AGENT_DIR", &agent_dir)
    .env("TMPDIR", dir.path())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  for key in SCRUB_ENV {
    daemon_command.env_remove(key);
  }
  daemon_command.env(
    eukhe_daemon::worker::WORKER_SUPERVISOR_LOST_EXIT_MS_ENV,
    "15000",
  );
  let mut daemon = daemon_command.spawn().expect("spawn TS daemon");
  let deadline = Instant::now() + Duration::from_secs(20);
  loop {
    if eukhe_platform::transport::connect_std(&socket).is_ok() {
      break;
    }
    assert!(Instant::now() < deadline, "TS daemon socket never appeared");
    std::thread::sleep(Duration::from_millis(50));
  }

  let rust = PathBuf::from(env!("CARGO_BIN_EXE_eukhe"));
  let pair = CliPair {
    ts: ts.clone(),
    rust: rust.clone(),
    dir: dir.path().to_path_buf(),
    agent_dir: agent_dir.clone(),
  };
  let mut failures: Vec<String> = Vec::new();
  let compare = |failures: &mut Vec<String>, ts_args: &[&str], rs_args: &[&str], label: &str| {
    pair.compare(failures, ts_args, rs_args, label);
  };

  compare(&mut failures, &["list"], &["list"], "empty list");
  let (mut wire, hello) = Wire::connect(&socket);
  assert_eq!(hello["type"], "daemon_hello", "TS daemon hello");
  let primary = create_session(&mut wire, "c1", "parity", &work, &sessions, None);
  let secondary = create_session(&mut wire, "c2", "parity-b", &work, &sessions, None);
  let tertiary = create_session(&mut wire, "c3", "parity-c", &work, &sessions, None);
  compare(&mut failures, &["list"], &["list"], "session table");

  let ts_list_json = run_cli(&ts, dir.path(), &agent_dir, &["list", "--json"]);
  let rs_list_json = run_cli(&rust, dir.path(), &agent_dir, &["list", "--json"]);
  let ts_json: Value = serde_json::from_str(&stdout(&ts_list_json)).expect("ts json");
  let rs_json: Value = serde_json::from_str(&stdout(&rs_list_json)).expect("rust json");
  if canonicalize(&ts_json) != canonicalize(&rs_json) {
    failures.push(format!("list --json: ts {ts_json} vs rs {rs_json}"));
  }

  compare(
    &mut failures,
    &["sessions"],
    &["sessions"],
    "sessions table",
  );
  compare(
    &mut failures,
    &["sessions", "--all"],
    &["sessions", "--all"],
    "sessions table --all",
  );
  compare(
    &mut failures,
    &["sessions", "--bogus"],
    &["sessions", "--bogus"],
    "sessions unknown option",
  );

  let rename: Vec<&str> = vec!["rename", primary.as_str(), "parity-renamed"];
  compare(&mut failures, &rename, &rename, "rename");
  let ts_send = run_cli(
    &ts,
    dir.path(),
    &agent_dir,
    &["send", secondary.as_str(), "differential message"],
  );
  let rs_send = run_cli(
    &rust,
    dir.path(),
    &agent_dir,
    &["send", tertiary.as_str(), "differential message"],
  );
  if ts_send.status.code() != rs_send.status.code()
    || !stdout(&ts_send).starts_with("Sent to ")
    || !stdout(&rs_send).starts_with("Sent to ")
  {
    failures.push(format!(
      "send: ts {:#?} vs rs {:#?}",
      (ts_send.status.code(), stdout(&ts_send), stderr(&ts_send)),
      (rs_send.status.code(), stdout(&rs_send), stderr(&rs_send))
    ));
  }
  compare(
    &mut failures,
    &["schedule", "list"],
    &["schedule", "list"],
    "schedule list",
  );
  let add: Vec<&str> = vec![
    "schedule",
    "add",
    primary.as_str(),
    "every 10 minutes",
    "--",
    "differential job",
  ];
  compare(&mut failures, &add, &add, "schedule add");
  compare(
    &mut failures,
    &["schedule", "list"],
    &["schedule", "list"],
    "schedule list after add",
  );
  compare(
    &mut failures,
    &["schedule", "list", "--all"],
    &["schedule", "list", "--all"],
    "schedule list --all",
  );
  compare(
    &mut failures,
    &["schedule", "list", "--json"],
    &["schedule", "list", "--json"],
    "schedule list --json",
  );
  let ts_schedule_json = run_cli(&ts, dir.path(), &agent_dir, &["schedule", "list", "--json"]);
  let job_ids: Vec<String> = serde_json::from_str::<Value>(&stdout(&ts_schedule_json))
    .expect("schedule list json")
    .get("jobs")
    .and_then(Value::as_array)
    .expect("jobs array")
    .iter()
    .map(|job| job["id"].as_str().expect("job id").to_string())
    .collect();
  assert_eq!(job_ids.len(), 2, "one stored job per CLI add");
  compare(
    &mut failures,
    &["schedule", "cancel", job_ids[0].as_str()],
    &["schedule", "cancel", job_ids[1].as_str()],
    "schedule cancel",
  );
  compare(
    &mut failures,
    &["schedule", "list"],
    &["schedule", "list"],
    "schedule list after cancel",
  );
  let socket_arg = socket.to_string_lossy().to_string();
  compare(
    &mut failures,
    &["schedule", "cancel"],
    &["schedule", "cancel"],
    "schedule cancel without id",
  );
  compare(
    &mut failures,
    &["schedule", "cancel", "a", "b"],
    &["schedule", "cancel", "a", "b"],
    "schedule cancel with two ids",
  );
  compare(
    &mut failures,
    &["schedule", "list", "--bogus-flag"],
    &["schedule", "list", "--bogus-flag"],
    "schedule list unknown flag",
  );
  compare(
    &mut failures,
    &["--daemon-socket", socket_arg.as_str(), "schedule", "list"],
    &["--daemon-socket", socket_arg.as_str(), "schedule", "list"],
    "daemon-socket before schedule list",
  );
  compare(
    &mut failures,
    &[
      "--daemon-socket",
      socket_arg.as_str(),
      "schedule",
      "cancel",
      "id",
    ],
    &[
      "--daemon-socket",
      socket_arg.as_str(),
      "schedule",
      "cancel",
      "id",
    ],
    "daemon-socket before schedule cancel",
  );
  let ts_stop_args: Vec<&str> = vec!["stop", primary.as_str()];
  let rust_stop_args: Vec<&str> = vec!["stop", tertiary.as_str()];
  compare(&mut failures, &ts_stop_args, &rust_stop_args, "stop");

  let ts_wake = run_cli(
    &ts,
    dir.path(),
    &agent_dir,
    &["send", "parity-renamed", "wake from ts"],
  );
  let rs_wake = run_cli(
    &rust,
    dir.path(),
    &agent_dir,
    &["send", "parity-c", "wake from rs"],
  );
  if ts_wake.status.code() != rs_wake.status.code()
    || stdout(&ts_wake) != "Sent to parity-renamed\n"
    || stdout(&rs_wake) != "Sent to parity-c\n"
  {
    failures.push(format!(
      "send wakes a saved session: ts {:#?} vs rs {:#?}",
      (ts_wake.status.code(), stdout(&ts_wake), stderr(&ts_wake)),
      (rs_wake.status.code(), stdout(&rs_wake), stderr(&rs_wake))
    ));
  }

  let _ = daemon.kill();
  let _ = daemon.wait();
  std::env::remove_var("TMPDIR");
  std::env::remove_var("EUKHE_CODING_AGENT_DIR");
  assert!(
    failures.is_empty(),
    "TS differential mismatches:\n{}",
    failures.join("\n---\n")
  );
}
