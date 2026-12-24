#![allow(
  clippy::large_futures,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss,
  clippy::too_many_lines
)]

use std::io::{BufRead, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nix::fcntl::{fcntl, FcntlArg::F_SETFL, OFlag};
use nix::pty::{openpty, Winsize};
use serde_json::{json, Value};

use eukhe_tui::agents_view::AgentsViewOptions;
use eukhe_tui::interactive::{InteractiveOptions, ModelSelection, SessionSelection};

use crate::ledger::ModeLedger;
use crate::{
  CHILD_MODE_ENV, CHILD_SOCKET_ENV, CHILD_TERM, KITTY_ANSWER, KITTY_FLAGS_PUSH, KITTY_QUERY,
};

pub(crate) struct DifferentialHarness {
  pub(crate) child: Child,
  pub(crate) master: PtyReader,
  listener: Option<std::os::unix::net::UnixListener>,
  server: Option<std::thread::JoinHandle<()>>,
  refusing: Arc<AtomicBool>,
  socket_path: PathBuf,
  pub(crate) before: Termios,
}

impl DifferentialHarness {
  pub(crate) fn start(spec: &ChildSpec) -> DifferentialHarness {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("tui.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).expect("bind mock socket");
    let refusing = Arc::new(AtomicBool::new(false));
    let server = std::thread::spawn({
      let listener = listener.try_clone().expect("clone mock listener");
      let stall = spec.stall;
      let refusing = Arc::clone(&refusing);
      move || MockSupervisor::serve(&listener, stall, &refusing)
    });

    let pty = openpty(
      Some(&Winsize {
        ws_row: 24,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
      }),
      None,
    )
    .expect("open pty");
    restart_output_only_on_xon(&pty.master);
    let before = Termios::capture(&pty.master);
    let child = spawn_child(spec, &socket, &pty.slave);
    std::mem::forget(dir);
    DifferentialHarness {
      child,
      master: PtyReader::new(pty.master),
      listener: Some(listener),
      server: Some(server),
      refusing,
      socket_path: socket,
      before,
    }
  }

  pub(crate) fn mark(&self) -> usize {
    self.master.mark()
  }

  pub(crate) fn write(&mut self, payload: &[u8]) {
    self.master.write(payload);
  }

  pub(crate) fn try_write(&mut self, payload: &[u8]) {
    self.master.try_write(payload);
  }

  pub(crate) fn wait_from_start(&mut self, needle: &[u8], what: &str) {
    self.master.wait_from(0, needle, what);
  }

  pub(crate) fn wait_from(&mut self, mark: usize, needle: &[u8], what: &str) {
    self.master.wait_from(mark, needle, what);
  }

  pub(crate) fn drain_until_quiet(&mut self, quiet_polls: usize) {
    self.master.drain_until_quiet(quiet_polls);
  }

  pub(crate) fn output(&self) -> Vec<u8> {
    self.master.output.clone()
  }

  pub(crate) fn wait_child_exit(&mut self, timeout: Duration) -> Option<i32> {
    let deadline = Instant::now() + timeout;
    loop {
      if let Some(status) = self.child.try_wait().ok().flatten() {
        return status.code();
      }
      if Instant::now() > deadline {
        return None;
      }
      std::thread::sleep(Duration::from_millis(25));
    }
  }

  pub(crate) fn answer_kitty_query(&mut self) {
    self.master.wait_raw_mode("the child's raw bracket");
    self.write(KITTY_ANSWER);
    self.wait_from_start(KITTY_QUERY, "the kitty capability query");
    self.wait_from_start(KITTY_FLAGS_PUSH, "the kitty flags push");
  }

  pub(crate) fn refuse_later_connections(&mut self) {
    let (Some(listener), Some(server)) = (self.listener.take(), self.server.take()) else {
      return;
    };
    self.refusing.store(true, Ordering::SeqCst);
    drop(listener);
    let wake = eukhe_types::platform::transport::connect_std(&self.socket_path)
      .expect("wake the mock accept loop");
    server.join().expect("the mock accept loop stops");
    drop(wake);
    assert!(
      std::os::unix::net::UnixStream::connect(&self.socket_path).is_err(),
      "the mock socket refuses once its accept loop stopped"
    );
  }

  pub(crate) fn assert_terminal_state_restored(&mut self, context: &str) {
    self.drain_until_quiet(10);
    let stream = self.output();
    std::fs::write(
      std::env::temp_dir().join("terminal-state-differential-stream.bin"),
      &stream,
    )
    .ok();
    let mut ledger = ModeLedger::default();
    ledger.scan(&stream);
    ledger.assert_delta_empty(context);
    let after = Termios::capture(&self.master.file);
    assert!(
      self.before.delta_is_empty(&after),
      "{context}: the pty's termios changed: before {:?} after {:?}",
      self.before.describe(),
      after.describe()
    );
  }
}

impl Drop for DifferentialHarness {
  fn drop(&mut self) {
    let _ = self.child.kill();
    if let Ok(null) = std::fs::File::open("/dev/null") {
      drop(std::mem::replace(&mut self.master.file, null));
    }
    let _ = self.child.wait();
  }
}

static HARNESS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn harness_lock() -> std::sync::MutexGuard<'static, ()> {
  match HARNESS_LOCK.lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  }
}

pub(crate) struct PtyReader {
  pub(crate) file: std::fs::File,
  pub(crate) output: Vec<u8>,
}

impl PtyReader {
  pub(crate) fn new(master: OwnedFd) -> PtyReader {
    let fd = master.as_raw_fd();
    fcntl(fd, F_SETFL(OFlag::O_NONBLOCK)).expect("pty master non-blocking");
    PtyReader {
      file: master.into(),
      output: Vec::new(),
    }
  }

  pub(crate) fn mark(&self) -> usize {
    self.output.len()
  }

  pub(crate) fn write(&mut self, payload: &[u8]) {
    self.file.write_all(payload).expect("write to the pty");
  }

  pub(crate) fn try_write(&mut self, payload: &[u8]) {
    let _ = self.file.write_all(payload);
    let _ = self.file.flush();
  }

  pub(crate) fn drain_until_quiet(&mut self, quiet_polls: usize) {
    let mut quiet = 0;
    while quiet < quiet_polls {
      let mut buffer = [0u8; 8192];
      match self.file.read(&mut buffer) {
        Ok(0) | Err(_) => quiet += 1,
        Ok(n) => {
          self.output.extend_from_slice(&buffer[..n]);
          quiet = 0;
        }
      }
      std::thread::sleep(Duration::from_millis(25));
    }
  }

  pub(crate) fn wait_from(&mut self, mark: usize, needle: &[u8], what: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
      if find_subsequence(&self.output[mark..], needle).is_some() {
        return;
      }
      let mut buffer = [0u8; 8192];
      match self.file.read(&mut buffer) {
        Ok(0) | Err(_) => {}
        Ok(n) => self.output.extend_from_slice(&buffer[..n]),
      }
      if Instant::now() > deadline {
        let text = String::from_utf8_lossy(&self.output[mark..]);
        panic!(
          "timeout waiting for {what} (needle {needle:?}); pty tail \
                     since mark:\n{text}"
        );
      }
      std::thread::sleep(Duration::from_millis(20));
    }
  }

  pub(crate) fn wait_raw_mode(&mut self, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
      let lflag = Termios::capture(&self.file).lflag;
      if lflag & (libc::ICANON | libc::ECHO) == 0 {
        return;
      }
      let mut buffer = [0u8; 8192];
      if let Ok(n) = self.file.read(&mut buffer) {
        self.output.extend_from_slice(&buffer[..n]);
      }
      assert!(
        Instant::now() <= deadline,
        "timeout waiting for {what} (lflag {lflag:#x})"
      );
      std::thread::sleep(Duration::from_millis(20));
    }
  }
}

pub(crate) fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
  if needle.is_empty() {
    return None;
  }
  haystack
    .windows(needle.len())
    .position(|window| window == needle)
}

pub(crate) struct Termios {
  iflag: libc::tcflag_t,
  oflag: libc::tcflag_t,
  cflag: libc::tcflag_t,
  lflag: libc::tcflag_t,
  line: libc::cc_t,
  cc: [libc::cc_t; libc::NCCS],
}

impl Termios {
  pub(crate) fn capture(fd: &impl AsFd) -> Termios {
    let raw = libc::termios::from(
      nix::sys::termios::tcgetattr(fd).expect("the harness could not read the pty's termios"),
    );
    #[cfg(target_os = "linux")]
    let line = raw.c_line;
    #[cfg(not(target_os = "linux"))]
    let line = 0;
    Termios {
      iflag: raw.c_iflag,
      oflag: raw.c_oflag,
      cflag: raw.c_cflag,
      lflag: raw.c_lflag,
      line,
      cc: raw.c_cc,
    }
  }

  pub(crate) fn delta_is_empty(&self, other: &Termios) -> bool {
    self.iflag == other.iflag
      && self.oflag == other.oflag
      && self.cflag == other.cflag
      && self.lflag == other.lflag
      && self.line == other.line
      && self.cc == other.cc
  }

  pub(crate) fn describe(&self) -> String {
    format!(
      "iflag={:#x} oflag={:#x} cflag={:#x} lflag={:#x}",
      self.iflag, self.oflag, self.cflag, self.lflag
    )
  }

  #[allow(dead_code)]
  pub(crate) fn input_flow_control_on(&self) -> bool {
    self.iflag & libc::IXON != 0
  }
}

pub(crate) fn restart_output_only_on_xon(master: &OwnedFd) {
  use nix::sys::termios::{tcgetattr, tcsetattr, InputFlags, SetArg};
  let mut termios = tcgetattr(master).expect("the harness could not read the pty's termios");
  termios.input_flags.remove(InputFlags::IXANY);
  tcsetattr(master, SetArg::TCSANOW, &termios)
    .expect("the harness could not set the pty's termios");
}

pub(crate) struct MockSupervisor;

impl MockSupervisor {
  pub(crate) fn serve(
    listener: &std::os::unix::net::UnixListener,
    stall: &'static [&'static str],
    refusing: &AtomicBool,
  ) {
    for stream in listener.incoming() {
      if refusing.load(Ordering::SeqCst) {
        return;
      }
      match stream {
        Ok(stream) => {
          std::thread::spawn(move || Self::serve_connection(stream, stall));
        }
        Err(_) => return,
      }
    }
  }

  pub(crate) fn serve_connection(
    stream: std::os::unix::net::UnixStream,
    stall: &'static [&'static str],
  ) {
    let write_stream = stream.try_clone().expect("clone mock socket");
    let mut writer = write_stream;
    let mut reader = std::io::BufReader::new(stream);
    write_json(
      &mut writer,
      &json!({
          "type": "daemon_hello",
          "protocol": { "name": "eukhe.daemon", "version": 7 },
          "serverCapabilities": [],
          "clientId": "mock",
      }),
    );
    let mut line = String::new();
    loop {
      line.clear();
      match reader.read_line(&mut line) {
        Ok(0) | Err(_) => break,
        Ok(_) => {}
      }
      let Ok(envelope) = serde_json::from_str::<Value>(line.trim()) else {
        continue;
      };
      let id = envelope.get("id").and_then(Value::as_str).unwrap_or("");
      let command = envelope.get("command").cloned().unwrap_or(Value::Null);
      let command_type = command
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
      if stall.contains(&command_type.as_str()) {
        continue;
      }
      match command_type.as_str() {
        "create" => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": "create",
                "success": true,
                "data": {
                    "activeSessionId": "s1",
                    "id": "s1",
                    "sessionId": "sess-1",
                    "sessionFile": "/tmp/sess-1.jsonl",
                },
            }),
          );
        }
        "attach" => {
          write_json(&mut writer, &attach_data(id));
        }
        _ => {
          write_json(
            &mut writer,
            &json!({
                "type": "response",
                "id": id,
                "command": command_type,
                "success": true,
                "data": {},
            }),
          );
        }
      }
    }
  }
}

pub(crate) fn write_json(writer: &mut std::os::unix::net::UnixStream, value: &Value) {
  let mut line = serde_json::to_string(value).expect("serialize mock frame");
  line.push('\n');
  writer.write_all(line.as_bytes()).expect("write mock frame");
  writer.flush().expect("flush mock frame");
}

pub(crate) fn attach_data(id: &str) -> Value {
  let messages: Vec<Value> = (0..4_u64)
    .map(|index| {
      let text = if index == 3 {
        "row 3 https://example.com/diff".to_string()
      } else {
        format!("row {index}")
      };
      let content = json!([{ "type": "text", "text": text }]);
      if index % 2 == 0 {
        json!({ "role": "user", "content": content, "timestamp": index })
      } else {
        json!({
            "role": "assistant",
            "content": content,
            "api": "faux",
            "provider": "faux",
            "model": "faux-1",
            "usage": eukhe_types::pi_ai::Usage::default(),
            "stopReason": "stop",
            "timestamp": index,
        })
      }
    })
    .collect();
  json!({
      "type": "response",
      "id": id,
      "command": "attach",
      "success": true,
      "data": {
          "protocol": { "name": "eukhe.daemon", "version": 7 },
          "activeSessionId": "s1",
          "snapshot": {
              "activeSessionId": "s1",
              "summary": { "id": "s1", "cwd": "/tmp" },
              "state": {
                  "activeSessionId": "s1",
                  "cwd": "/tmp",
                  "sessionId": "sess-1",
                  "sessionName": "terminal state differential",
                  "model": null,
                  "isStreaming": false,
                  "isCompacting": false,
                  "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
              },
              "messages": messages,
              "lastEventSequence": 0,
              "lastEventCursor": null,
          },
          "client": { "id": "mock", "capabilities": [] },
          "lastEventSequence": 0,
          "lastEventCursor": null,
      },
  })
}

#[derive(Clone, Copy)]
pub(crate) enum ChildSession {
  OwnTerminal,
  RunnerGroup,
}

pub(crate) struct ChildSpec {
  mode: &'static str,
  stall: &'static [&'static str],
  env: Vec<(&'static str, String)>,
  session: ChildSession,
}

impl ChildSpec {
  pub(crate) fn new(mode: &'static str) -> ChildSpec {
    ChildSpec {
      mode,
      stall: &[],
      env: Vec::new(),
      session: ChildSession::OwnTerminal,
    }
  }

  pub(crate) fn stall(mut self, stall: &'static [&'static str]) -> ChildSpec {
    self.stall = stall;
    self
  }

  pub(crate) fn env(mut self, key: &'static str, value: impl Into<String>) -> ChildSpec {
    self.env.push((key, value.into()));
    self
  }

  pub(crate) fn session(mut self, session: ChildSession) -> ChildSpec {
    self.session = session;
    self
  }
}

const CHILD_OWN_TERMINAL_ENV: &str = "EUKHE_DIFF_CHILD_OWN_TERMINAL";

pub(crate) fn enter_child_session() {
  if std::env::var_os(CHILD_OWN_TERMINAL_ENV).is_some() {
    crate::ctty::claim_controlling_tty();
  }
}

pub(crate) fn spawn_child(spec: &ChildSpec, socket: &Path, slave: &OwnedFd) -> Child {
  let mut command = Command::new(std::env::current_exe().expect("test binary"));
  command
    .arg("--exact")
    .arg(child_mode_test_name(spec.mode))
    .env(CHILD_MODE_ENV, spec.mode)
    .env(CHILD_SOCKET_ENV, socket);
  for (key, value) in &spec.env {
    command.env(key, value);
  }
  command
    .env("TERM", CHILD_TERM)
    .env_remove("TMUX")
    .env_remove("STY")
    .env_remove("ZELLIJ")
    .env_remove("SSH_CONNECTION")
    .env_remove("SSH_TTY")
    .env_remove("KITTY_WINDOW_ID")
    .env_remove("GHOSTTY_RESOURCES_DIR")
    .env_remove("WEZTERM_PANE")
    .env_remove("TERM_PROGRAM")
    .env_remove(CHILD_OWN_TERMINAL_ENV)
    .stdin(slave_as_stdio(slave))
    .stdout(slave_as_stdio(slave))
    .stderr(slave_as_stdio(slave));
  match spec.session {
    ChildSession::OwnTerminal => {
      command.env(CHILD_OWN_TERMINAL_ENV, "1");
    }
    ChildSession::RunnerGroup => {
      command.process_group(0);
    }
  }
  command.spawn().expect("spawn pty child")
}

pub(crate) fn slave_as_stdio(slave: &OwnedFd) -> Stdio {
  slave.try_clone().expect("clone pty slave").into()
}

pub(crate) fn child_mode_test_name(mode: &str) -> &'static str {
  match mode {
    "chat" => "diff_chat_child_mode",
    "view" => "diff_view_child_mode",
    "selector" => "diff_selector_child_mode",
    "replay" => "diff_replay_child_mode",
    other => panic!("unknown child mode {other}"),
  }
}

pub(crate) fn quiet_child_epilogue() {
  let null = std::fs::OpenOptions::new()
    .write(true)
    .open("/dev/null")
    .expect("/dev/null");
  let _ = nix::unistd::dup2(null.as_raw_fd(), 1);
  let _ = nix::unistd::dup2(null.as_raw_fd(), 2);
}

pub(crate) fn child_options(socket: PathBuf) -> InteractiveOptions {
  InteractiveOptions {
    budget: None,
    models: None,
    socket_path: socket,
    cwd: PathBuf::from("/tmp"),
    session_dir: None,
    script_path: None,
    model_selection: ModelSelection::default(),
    model_catalog: Vec::new(),
    model_configured_providers: std::collections::HashSet::default(),
    model_recent_models: Vec::new(),
    default_thinking_level: None,
    no_session: false,
    session: SessionSelection::New,
    initial_message: None,
    show_images: true,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    layout: eukhe_tui::studio::Layout::Terminal,
    theme: "forge".to_string(),
    code_block_indent: "  ".to_string(),
    tree_filter_mode: String::new(),
    branch_summary_skip_prompt: false,
    version: "0.0.0".to_string(),
    client_auth: None,
    provider_auth: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    session_rlm_depth: None,
    prompt_stash: std::sync::Arc::default(),
    session_has_children: false,
    restore_dock_focus: false,
    client_settings: None,
    dictation: None,
    daemon_launcher: None,
    restart: None,
  }
}

pub(crate) fn view_options(socket: PathBuf, anchor: Option<String>) -> AgentsViewOptions {
  AgentsViewOptions {
    socket_path: socket,
    cwd: PathBuf::from("/tmp"),
    session_dir: None,
    theme: eukhe_tui::theme::Theme::builtin("forge", eukhe_tui::theme::ColorMode::TrueColor),
    version: "0.0.0".to_string(),
    anchor_session_id: anchor,
    return_active_session_id: None,
    scope: None,
    query: None,
    expanded_ancestors: Vec::new(),
    selected_row_identity: None,
    selected_key: None,
    status_message: None,
    keybindings: eukhe_tui::keybindings::KeybindingsManager::new(),
    show_hardware_cursor: false,
    screen_mode: eukhe_tui::screen_mode::ScreenMode::Inline,
    incident_notice_state: None,
    create_config: serde_json::json!({}),
  }
}
