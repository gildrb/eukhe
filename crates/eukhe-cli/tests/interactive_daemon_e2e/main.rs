#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]

use std::fmt::Write as _;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use eukhe_types::daemon::DaemonCommand;

#[path = "../support/eukhe.rs"]
mod eukhe;
#[path = "../../../eukhe-daemon/tests/support/process.rs"]
mod process;
use eukhe::{daemon_mode_args, eukhe_command, scrub_provider_keys};
use process::Daemon;
#[path = "../../../eukhe-daemon/tests/support/process_table.rs"]
mod process_table;
use process_table::{child_pids_of, process_alive};

#[path = "../support/durable_store.rs"]
mod durable_store;

use durable_store::{read_transcript, session_dirs, storage_contains, try_read_transcript};

const MINIMAL_PNG: &[u8] = &[
  137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0,
  0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 240, 31, 0, 5, 0,
  1, 255, 137, 153, 61, 29, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn install_clipboard_fixture() {
  static INSTALLED: std::sync::LazyLock<()> = std::sync::LazyLock::new(|| {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let fixture = dir.join("clipboard-fixture.png");
    let staged = dir.join(format!("clipboard-fixture.png.{}", std::process::id()));
    std::fs::write(&staged, MINIMAL_PNG).expect("write the clipboard fixture");
    std::fs::rename(&staged, &fixture).expect("place the clipboard fixture");
    std::env::set_var("EUKHE_TEST_CLIPBOARD_IMAGE", &fixture);
  });
  std::sync::LazyLock::force(&INSTALLED);
}

struct Supervisor(Daemon);

impl std::ops::Deref for Supervisor {
  type Target = Daemon;

  fn deref(&self) -> &Daemon {
    &self.0
  }
}

impl Drop for Supervisor {
  fn drop(&mut self) {
    graceful_shutdown(&self.0.socket);
    let _ = std::fs::remove_file(&self.0.socket);
  }
}

fn kill_worker(pid: u32) {
  for round in 0..2 {
    if let Ok(raw) = i32::try_from(pid) {
      let _ = nix::sys::signal::kill(
        nix::unistd::Pid::from_raw(raw),
        nix::sys::signal::Signal::SIGKILL,
      );
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while process_alive(pid) {
      if Instant::now() >= deadline {
        break;
      }
      std::thread::sleep(Duration::from_millis(20));
    }
    if !process_alive(pid) {
      return;
    }
    eprintln!("worker {pid} survived teardown kill round {round}; re-killing");
  }
  eprintln!("worker {pid} still alive after two teardown kills");
}

struct DetachedDaemon {
  socket: PathBuf,
}

impl Drop for DetachedDaemon {
  fn drop(&mut self) {
    let supervisor_pid = graceful_shutdown(&self.socket);
    if let Some(pid) = supervisor_pid {
      let worker_pids = child_pids_of(pid);
      let deadline = Instant::now() + Duration::from_secs(10);
      while process_alive(pid) {
        if Instant::now() >= deadline {
          eprintln!("spawned supervisor {pid} missed the shutdown deadline; killing");
          if let Ok(raw) = i32::try_from(pid) {
            let _ = nix::sys::signal::kill(
              nix::unistd::Pid::from_raw(raw),
              nix::sys::signal::Signal::SIGKILL,
            );
          }
          break;
        }
        std::thread::sleep(Duration::from_millis(20));
      }
      for worker in worker_pids {
        kill_worker(worker);
      }
    }
    let _ = std::fs::remove_file(&self.socket);
  }
}

fn assert_daemon_stops_clean(socket: &Path) {
  use std::io::{BufRead, BufReader, Write};

  let stream =
    eukhe_types::platform::transport::connect_std(socket).expect("connect the spawned daemon");
  let write_half = stream.try_clone().expect("clone socket");
  let mut reader = BufReader::new(stream);
  let mut writer = write_half;
  let mut hello = String::new();
  reader.read_line(&mut hello).expect("read daemon_hello");
  let hello: serde_json::Value = serde_json::from_str(hello.trim()).expect("parse hello");
  let supervisor_pid = hello["supervisorPid"].as_u64().expect("supervisorPid") as u32;
  let worker_pids = child_pids_of(supervisor_pid);

  let command = serde_json::json!({
      "type": "command",
      "id": "stop-assert",
      "protocol": { "name": "eukhe.daemon", "version": 7 },
      "command": { "type": "shutdown" },
  });
  let mut line = serde_json::to_string(&command).expect("serialize");
  line.push('\n');
  writer.write_all(line.as_bytes()).expect("send shutdown");
  writer.flush().expect("flush");

  let deadline = Instant::now() + Duration::from_secs(10);
  while process_alive(supervisor_pid) {
    assert!(
      Instant::now() < deadline,
      "the spawned supervisor {supervisor_pid} did not exit after shutdown"
    );
    std::thread::sleep(Duration::from_millis(50));
  }
  #[cfg(target_os = "linux")]
  assert!(
    !eukhe_types::platform::endpoints::endpoint_exists(socket),
    "the spawned supervisor closed its socket and removed its file"
  );
  for pid in worker_pids {
    let deadline = Instant::now() + Duration::from_secs(10);
    while process_alive(pid) {
      assert!(
        Instant::now() < deadline,
        "worker {pid} leaked after shutdown"
      );
      std::thread::sleep(Duration::from_millis(50));
    }
  }
}

#[cfg(not(target_os = "linux"))]
async fn assert_the_next_start_reclaims_the_socket(socket: &Path, spawn_cwd: &Path) {
  use std::os::unix::fs::MetadataExt;
  let stale = std::fs::metadata(socket)
    .expect("the exit leaves its socket file")
    .ino();
  assert!(
    std::os::unix::net::UnixStream::connect(socket).is_err(),
    "nothing serves the left-behind socket file"
  );
  let exe = PathBuf::from(env!("CARGO_BIN_EXE_eukhe"));
  eukhe_cli::ensure_daemon_running_with(
    &exe,
    eukhe_client::daemon_build::Build::THIS,
    socket,
    spawn_cwd,
    eukhe_client::daemon_build::Caller::Interactive,
  )
  .await
  .expect("the next start reclaims the left-behind socket");
  assert_ne!(
    std::fs::metadata(socket)
      .expect("the successor's socket file")
      .ino(),
    stale,
    "the successor bound a fresh socket file in place of the stale one"
  );
  assert_daemon_stops_clean(socket);
}

fn graceful_shutdown(socket: &Path) -> Option<u32> {
  use std::io::{BufRead, BufReader, Write};

  let Ok(stream) = eukhe_types::platform::transport::connect_std(socket) else {
    return None;
  };
  let Ok(write_half) = stream.try_clone() else {
    return None;
  };
  let mut reader = BufReader::new(stream);
  let mut writer = write_half;
  let mut hello = String::new();
  let _ = reader.read_line(&mut hello);
  let supervisor_pid = serde_json::from_str::<serde_json::Value>(hello.trim())
    .ok()
    .and_then(|hello| hello["supervisorPid"].as_u64())
    .map(|pid| pid as u32);

  let command = serde_json::json!({
      "type": "command",
      "id": "test-shutdown",
      "protocol": { "name": "eukhe.daemon", "version": 7 },
      "command": { "type": "shutdown" },
  });
  let Ok(mut line) = serde_json::to_string(&command) else {
    return None;
  };
  line.push('\n');
  if writer.write_all(line.as_bytes()).is_err() {
    return None;
  }
  let _ = writer.flush();
  let _ = reader
    .get_ref()
    .set_read_timeout(Some(Duration::from_secs(5)));
  let mut response = String::new();
  let _ = reader.read_line(&mut response);
  supervisor_pid
}

const HEADLESS_RUN_BOUND: Duration = Duration::from_secs(300);

async fn run_headless_bounded(
  options: eukhe_tui::interactive::InteractiveOptions,
  plan: eukhe_tui::interactive::HeadlessPlan,
) -> anyhow::Result<eukhe_tui::interactive::InteractiveOutcome> {
  let started = Instant::now();
  match tokio::time::timeout(
        HEADLESS_RUN_BOUND,
        eukhe_tui::interactive::run_interactive(options, eukhe_tui::interactive::UiMode::Headless(plan)),
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(tokio::time::error::Elapsed { .. }) => panic!(
            "the headless run exceeded the {HEADLESS_RUN_BOUND:?} wall after {:?}: the wedge class - a turn never settled and the idle gate never opened",
            started.elapsed()
        ),
    }
}

fn sweep_orphan_test_daemons() {
  static SWEEPED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
  if SWEEPED.set(()).is_err() {
    return;
  }
  let mut swept = 0;
  for row in process_table::snapshot() {
    if !row.runs(&["--mode", "daemon"]) {
      continue;
    }
    let args: Vec<&str> = row.args.split_whitespace().collect();
    let Some(socket) = args
      .iter()
      .position(|arg| *arg == "--daemon-socket")
      .and_then(|at| args.get(at + 1))
    else {
      continue;
    };
    let orphan_socket_dir = Path::new(socket)
      .parent()
      .and_then(Path::file_name)
      .and_then(|name| name.to_str())
      .is_some_and(|name| name.starts_with(".tmp"));
    if !orphan_socket_dir {
      continue;
    }
    if row.ppid != 1 && process_alive(row.ppid) {
      continue;
    }
    let pid = row.pid;
    let Ok(raw) = i32::try_from(pid) else {
      continue;
    };
    let _ = nix::sys::signal::kill(
      nix::unistd::Pid::from_raw(raw),
      nix::sys::signal::Signal::SIGKILL,
    );
    swept += 1;
  }
  if swept > 0 {
    eprintln!("swept {swept} orphan test daemon(s) (socket dir gone) before spawning");
  }
}

fn spawn_supervisor(dir: &Path) -> Supervisor {
  spawn_supervisor_with(dir, |_| {})
}

fn spawn_supervisor_with(dir: &Path, configure: impl FnOnce(&mut Command)) -> Supervisor {
  sweep_orphan_test_daemons();
  let socket = dir.join("daemon.sock");
  let agent_dir = dir.join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  let mut command = eukhe_command();
  daemon_mode_args(&mut command, &socket, &agent_dir);
  scrub_provider_keys(&mut command).env("EUKHE_DAEMON_WORKER_CONNECT_TIMEOUT_MS", "90000");
  configure(&mut command);
  let mut command = die_with_test_binary(&command);
  Supervisor(Daemon::spawn_listening(
    &mut command,
    &socket,
    Duration::from_mins(1),
  ))
}

const PDEATHSIG_EXEC_ENV: &str = "EUKHE_INTERACTIVE_DAEMON_PDEATHSIG_EXEC";

fn die_with_test_binary(command: &Command) -> Command {
  let argv: Vec<&str> = std::iter::once(command.get_program())
    .chain(command.get_args())
    .map(|arg| arg.to_str().expect("a UTF-8 daemon argument"))
    .collect();
  let mut trampoline = Command::new(std::env::current_exe().expect("test binary"));
  trampoline
    .args(["--exact", "pdeathsig_trampoline_child_mode"])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  for (key, value) in command.get_envs() {
    match value {
      Some(value) => trampoline.env(key, value),
      None => trampoline.env_remove(key),
    };
  }
  if let Some(dir) = command.get_current_dir() {
    trampoline.current_dir(dir);
  }
  trampoline.env(
    PDEATHSIG_EXEC_ENV,
    serde_json::to_string(&argv).expect("encode the daemon argv"),
  );
  trampoline
}

#[test]
fn pdeathsig_trampoline_child_mode() {
  let Ok(encoded) = std::env::var(PDEATHSIG_EXEC_ENV) else {
    return;
  };
  let command_line: Vec<String> = serde_json::from_str(&encoded).expect("decode the daemon argv");
  let (program, args) = command_line.split_first().expect("the daemon program");
  #[cfg(target_os = "linux")]
  rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::KILL))
    .expect("arm the parent-death signal");
  let error = Command::new(program)
    .args(args)
    .env_remove(PDEATHSIG_EXEC_ENV)
    .exec();
  panic!("exec the daemon {program}: {error}");
}

async fn create_session_via_daemon(
  socket: &Path,
  script_path: &Path,
  script: &serde_json::Value,
  cwd: &Path,
  session_dir: &Path,
) -> String {
  std::fs::write(script_path, script.to_string()).expect("write script");
  let (client, _events) = eukhe_client::daemon_client::DaemonClient::connect(socket)
    .await
    .expect("connect supervisor");
  let data = client
    .request_ok(DaemonCommand::Create {
      id: None,
      session_path: None,
      continue_recent: None,
      no_session: None,
      name: None,
      config: Some(serde_json::json!({
          "cwd": cwd.display().to_string(),
          "sessionDir": session_dir.display().to_string(),
          "script": script_path.display().to_string(),
      })),
      runtime_metadata: None,
      lifecycle: None,
      env: None,
      launch_env: None,
      rest: serde_json::Map::default(),
    })
    .await
    .expect("create session");
  client.close();
  data
    .get("activeSessionId")
    .or_else(|| data.get("id"))
    .and_then(serde_json::Value::as_str)
    .expect("session id")
    .to_string()
}

fn base_options(
  supervisor: &Supervisor,
  dir: &Path,
  session_dir: &Path,
) -> eukhe_tui::interactive::InteractiveOptions {
  eukhe_tui::interactive::InteractiveOptions {
    budget: None,
    models: None,
    socket_path: supervisor.socket.clone(),
    cwd: dir.to_path_buf(),
    session_dir: Some(session_dir.to_path_buf()),
    script_path: Some(dir.join("script.json")),
    model_selection: eukhe_tui::interactive::ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: eukhe_tui::interactive::SessionSelection::New,
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    initial_message: None,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    client_settings: None,
    provider_auth: None,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  }
}

fn a_session_persisted_a_png(session_dir: &Path) -> bool {
  session_dirs(session_dir).iter().any(|storage| {
    read_transcript(storage)
      .entries
      .iter()
      .filter_map(|entry| entry["model"].as_array())
      .flatten()
      .filter_map(|message| message["content"].as_array())
      .flatten()
      .any(|block| block["type"] == "image" && block["mimeType"] == "image/png")
  })
}

mod commands;
mod model_switch;
mod panes;
mod rendering;
mod sessions;
mod stash;
