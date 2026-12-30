#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]

use std::io::{BufRead, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nix::fcntl::{fcntl, FcntlArg::F_SETFL, OFlag};
use nix::pty::{openpty, Winsize};
use nix::sys::signal::{kill, Signal};
use nix::sys::wait::{waitpid, WaitPidFlag, WaitStatus};
use nix::unistd::Pid;
use serde_json::{json, Value};

use eukhe_tui::interactive::{run_interactive, UiMode};
#[path = "support/terminal_options.rs"]
mod terminal_options;
use terminal_options::child_options;

const PASTE_ENABLE: &str = "\x1b[?2004h";
const PASTE_DISABLE: &str = "\x1b[?2004l";
const DOCK_ROW: &str = "[T] /tmp";

const KITTY_QUERY: &str = "\x1b[?u\x1b[c";

const CHILD_SOCKET_ENV: &str = "EUKHE_SUSPEND_CHILD_SOCKET";

static WIRE_LOG: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn log_wire(frame: &str) {
  WIRE_LOG
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
    .push(frame.to_string());
}

fn wire_log_dump() -> String {
  WIRE_LOG
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
    .join("\n")
}

#[test]
fn suspend_child_mode() {
  let Ok(socket) = std::env::var(CHILD_SOCKET_ENV) else {
    return;
  };
  let options = child_options(PathBuf::from(socket));
  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let _ = runtime.block_on(run_interactive(options, UiMode::Terminal));
}

static HARNESS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn sigtstp_session_runner() -> bool {
  if nix::unistd::tcgetpgrp(std::io::stdin()).is_err() {
    eprintln!(
      "no controlling-terminal session on the runner (tcgetpgrp(fd 0) \
             failed); skipping the tests that need one to drive the \
             stop/continue signal cycle"
    );
    return false;
  }
  true
}

fn lead_fresh_session() -> bool {
  static HAD_CTTY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
  *HAD_CTTY.get_or_init(|| {
    if !sigtstp_session_runner() {
      return false;
    }
    if let Err(error) = nix::unistd::setsid() {
      panic!("the harness could not start a fresh session: {error}");
    }
    true
  })
}

#[test]
fn ctrl_z_releases_the_modes_stops_and_sigcont_re_applies() {
  if !lead_fresh_session() {
    return;
  }
  let _lock = match HARNESS_LOCK.lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  };
  let mut harness = SuspendHarness::start(/*editor*/ None);

  harness.wait_from_start(PASTE_ENABLE, "startup bracketed-paste enable");

  harness.wait_from_start(KITTY_QUERY, "the first mount's kitty query");
  harness.wait_from_start(DOCK_ROW, "the first frame rendered");

  let mark_suspend = harness.mark();
  harness.write(&[0x1a]);
  harness.wait_from(
    mark_suspend,
    PASTE_DISABLE,
    "suspend bracketed-paste release",
  );

  wait_for_stopped(
    harness.child_id(),
    "the app.suspend cycle stopped the group",
  );

  harness.drain_until_quiet(8);
  let mark_resume = harness.mark();
  kill(Pid::from_raw(harness.child_id() as i32), Signal::SIGCONT).expect("SIGCONT");
  harness.wait_from(
    mark_resume,
    DOCK_ROW,
    "the SIGCONT resume repaints the live area",
  );

  let mark_typed = harness.mark();
  harness.write(b"typed-after-resume");
  harness.wait_from_bounded(
    mark_typed,
    "typed-after-resume",
    "the resumed editor renders the typed text",
    Duration::from_millis(1500),
  );

  harness.drain_until_quiet(4);
  let resume_region = harness.region_since(mark_resume);
  assert!(
    find_subsequence(&resume_region, KITTY_QUERY.as_bytes()).is_none(),
    "the SIGCONT resume re-queried the kitty protocol; the query is \
         once-per-process and must not run again"
  );

  harness.finish();
}

#[test]
fn ctrl_g_hands_the_terminal_to_the_external_editor() {
  use std::os::unix::fs::PermissionsExt;

  lead_fresh_session();
  let _lock = match HARNESS_LOCK.lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  };
  let dir = tempfile::TempDir::new().expect("temp dir");
  let editor = dir.path().join("editor.sh");
  std::fs::write(
    &editor,
    "#!/bin/sh\ntrap '' INT\nkill -INT 0\nprintf 'edited externally\n' > \"$1\"\n",
  )
  .expect("write editor script");
  std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755))
    .expect("chmod editor script");
  let mut harness = SuspendHarness::start(Some(&editor));

  harness.wait_from_start(PASTE_ENABLE, "startup bracketed-paste enable");

  harness.wait_from_start(DOCK_ROW, "the first frame rendered");

  let mark_draft = harness.mark();
  harness.write(b"draft");
  harness.wait_from(mark_draft, "draft", "the draft rendered in the editor");

  let mark_edit = harness.mark();
  harness.write(&[0x07]);
  harness.wait_from(
    mark_edit,
    "edited externally",
    "the editor child's text replaced the draft",
  );

  let mark_typed = harness.mark();
  harness.write(b"x");
  harness.wait_from_bounded(
    mark_typed,
    "edited externallyx",
    "the typed key joined the single-line edit",
    Duration::from_secs(10),
  );

  harness.finish();
}

struct SuspendHarness {
  child: Child,
  _server: std::thread::JoinHandle<()>,
  master: PtyReader,
}

impl SuspendHarness {
  fn start(editor: Option<&std::path::Path>) -> SuspendHarness {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("tui.sock");
    let supervisor = MockSupervisor::bind(&socket);
    let server = std::thread::spawn(move || supervisor.serve());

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

    let child = spawn_child(&socket, &pty.slave, editor);
    std::mem::forget(dir);
    SuspendHarness {
      child,
      _server: server,
      master: PtyReader::new(pty.master),
    }
  }

  fn child_id(&self) -> u32 {
    self.child.id()
  }

  fn mark(&self) -> usize {
    self.master.mark()
  }

  fn write(&mut self, payload: &[u8]) {
    self.master.write(payload);
  }

  fn wait_from_start(&mut self, needle: &str, what: &str) {
    self.master.wait_from(0, needle, what);
  }

  fn wait_from(&mut self, mark: usize, needle: &str, what: &str) {
    self.master.wait_from(mark, needle, what);
  }

  fn wait_from_bounded(&mut self, mark: usize, needle: &str, what: &str, bound: Duration) {
    self.master.wait_from_bounded(mark, needle, what, bound);
  }

  fn region_since(&self, mark: usize) -> Vec<u8> {
    self.master.region_since(mark)
  }

  fn drain_until_quiet(&mut self, quiet_polls: usize) {
    self.master.drain_until_quiet(quiet_polls);
  }

  fn finish(mut self) {
    let _ = self.child.kill();
    let _ = self.child.wait();
  }
}

struct PtyReader {
  file: std::fs::File,
  output: Vec<u8>,
}

impl PtyReader {
  fn new(master: OwnedFd) -> PtyReader {
    let fd = master.as_raw_fd();
    fcntl(fd, F_SETFL(OFlag::O_NONBLOCK)).expect("pty master non-blocking");
    PtyReader {
      file: master.into(),
      output: Vec::new(),
    }
  }

  fn mark(&self) -> usize {
    self.output.len()
  }

  fn region_since(&self, mark: usize) -> Vec<u8> {
    self.output[mark..].to_vec()
  }

  fn write(&mut self, payload: &[u8]) {
    self.file.write_all(payload).expect("write to the pty");
  }

  fn drain_until_quiet(&mut self, quiet_polls: usize) {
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

  fn wait_from(&mut self, mark: usize, needle: &str, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
      if find_subsequence(&self.output[mark..], needle.as_bytes()).is_some() {
        return;
      }
      let mut buffer = [0u8; 8192];
      let result = self.file.read(&mut buffer);
      match result {
        Ok(0) | Err(_) => {}
        Ok(n) => self.output.extend_from_slice(&buffer[..n]),
      }
      if Instant::now() > deadline {
        let text = String::from_utf8_lossy(&self.output[mark..]);
        panic!(
                    "timeout waiting for {what} (needle {needle:?}); wire log:\n{}\npty tail since mark:\n{text}",
                    wire_log_dump()
                );
      }
      std::thread::sleep(Duration::from_millis(20));
    }
  }

  fn wait_from_bounded(&mut self, mark: usize, needle: &str, what: &str, bound: Duration) {
    let deadline = Instant::now() + bound;
    loop {
      if find_subsequence(&self.output[mark..], needle.as_bytes()).is_some() {
        return;
      }
      let mut buffer = [0u8; 8192];
      let result = self.file.read(&mut buffer);
      match result {
        Ok(0) | Err(_) => {}
        Ok(n) => self.output.extend_from_slice(&buffer[..n]),
      }
      if Instant::now() > deadline {
        let text = String::from_utf8_lossy(&self.output[mark..]);
        panic!(
          "{what} missed the {bound:?} bound (needle {needle:?}); \
                     pty tail since mark:\n{text}"
        );
      }
      std::thread::sleep(Duration::from_millis(10));
    }
  }
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
  haystack
    .windows(needle.len())
    .position(|window| window == needle)
}

fn spawn_child(
  socket: &std::path::Path,
  slave: &OwnedFd,
  editor: Option<&std::path::Path>,
) -> Child {
  let mut command = Command::new(std::env::current_exe().expect("test binary"));
  command
    .arg("--exact")
    .arg("suspend_child_mode")
    .env(CHILD_SOCKET_ENV, socket)
    .env_remove("TMUX");
  if let Some(editor) = editor {
    command.env("VISUAL", editor);
  }
  command
    .stdin(slave_as_stdio(slave))
    .stdout(slave_as_stdio(slave))
    .stderr(slave_as_stdio(slave))
    .process_group(0);
  command.spawn().expect("spawn child")
}

fn slave_as_stdio(slave: &OwnedFd) -> Stdio {
  slave.try_clone().expect("clone pty slave").into()
}

fn wait_for_stopped(pid: u32, what: &str) {
  let deadline = Instant::now() + Duration::from_secs(10);
  loop {
    match waitpid(
      Pid::from_raw(pid as i32),
      Some(WaitPidFlag::WNOHANG | WaitPidFlag::WUNTRACED),
    ) {
      Ok(WaitStatus::Stopped(_, _)) => return,
      Ok(WaitStatus::Exited(..)) => panic!("{what}: the child exited instead"),
      _ if Instant::now() > deadline => panic!("timeout waiting for SIGTSTP: {what}"),
      _ => std::thread::sleep(Duration::from_millis(50)),
    }
  }
}

struct MockSupervisor {
  listener: std::os::unix::net::UnixListener,
}

impl MockSupervisor {
  fn bind(socket: &std::path::Path) -> Self {
    MockSupervisor {
      listener: std::os::unix::net::UnixListener::bind(socket).expect("bind mock socket"),
    }
  }

  fn serve(self) {
    let Ok((stream, _)) = self.listener.accept() else {
      return;
    };
    log_wire("[accept] the child connected");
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
      log_wire(&format!("[req] {line}"));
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

fn write_json(writer: &mut std::os::unix::net::UnixStream, value: &Value) {
  let mut line = serde_json::to_string(value).expect("serialize mock frame");
  log_wire(&format!("[res] {line}"));
  line.push('\n');
  writer.write_all(line.as_bytes()).expect("write mock frame");
  writer.flush().expect("flush mock frame");
}

fn attach_data(id: &str) -> Value {
  let messages: Vec<Value> = (0..4_u64)
    .map(|index| {
      let text = json!([{ "type": "text", "text": format!("row {index}") }]);
      if index % 2 == 0 {
        json!({ "role": "user", "content": text, "timestamp": index })
      } else {
        json!({
            "role": "assistant",
            "content": text,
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
                  "sessionName": "suspend session",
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
