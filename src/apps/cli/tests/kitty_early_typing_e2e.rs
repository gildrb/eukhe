#![allow(
  clippy::large_futures,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss,
  clippy::too_many_lines
)]

use std::io::{BufRead, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nix::fcntl::{fcntl, FcntlArg::F_SETFL, OFlag};
use nix::pty::{openpty, Winsize};
use serde_json::{json, Value};

use eukhe_tui::interactive::{run_interactive, UiMode};
#[path = "support/terminal_options.rs"]
mod terminal_options;
use terminal_options::child_options;
#[path = "support/kitty_probe.rs"]
mod kitty_probe;
use kitty_probe::{attach_data, contains, find_subsequence, find_subsequence_all, write_json};

#[path = "support/ctty.rs"]
mod ctty;

const KITTY_QUERY: &[u8] = b"\x1b[?u";
const KITTY_FLAGS_PUSH: &[u8] = b"\x1b[>7u";
const DA1_ANSWER: &[u8] = b"\x1b[?62;c";
const KITTY_ANSWER: &[u8] = b"\x1b[?7u\x1b[?62;c";
const EARLY_KEY: &[u8] = b"Q";
const EARLY_KEY_BOUND: Duration = Duration::from_millis(150);
const CHILD_SOCKET_ENV: &str = "EUKHE_EARLY_TYPING_CHILD_SOCKET";

#[test]
fn early_typing_child_mode() {
  let Ok(socket) = std::env::var(CHILD_SOCKET_ENV) else {
    return;
  };
  ctty::claim_controlling_tty();
  let options = child_options(PathBuf::from(socket));
  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  runtime.block_on(async move {
    let _ = run_interactive(options.clone(), UiMode::Terminal)
      .await
      .expect("the chat surface ran");
  });
}

static HARNESS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn early_typing_inside_the_probe_window_renders_before_the_settle() {
  let _lock = match HARNESS_LOCK.lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  };
  let mut harness = EarlyTypingHarness::start();

  let t_query = harness
    .chunk_time_of(KITTY_QUERY)
    .expect("the kitty capability query is on the wire");
  harness.assert_query_count(1);

  EarlyTypingHarness::sleep_until(t_query + Duration::from_millis(30));
  harness.write(EARLY_KEY);
  let latency = harness
    .time_until_painted_since(EARLY_KEY, Duration::from_secs(5))
    .expect("the early key rendered");
  assert!(
    latency < EARLY_KEY_BOUND,
    "the in-window key rendered in {latency:?} (bound {EARLY_KEY_BOUND:?}) — \
         the probe window is holding early typing again"
  );

  harness.drain_until_quiet(10);
  let mark = harness.mark();
  harness.write(b"R");
  harness.wait_from(mark, b"R", "the follow-up key renders");
  harness.assert_query_count(1);
  harness.finish();
}

#[test]
fn a_kitty_terminal_upgrades_and_a_da1_terminal_settles_without_flags() {
  let _lock = match HARNESS_LOCK.lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  };

  let mut kitty = EarlyTypingHarness::start();
  let t_query = kitty
    .chunk_time_of(KITTY_QUERY)
    .expect("the kitty capability query is on the wire");
  EarlyTypingHarness::sleep_until(t_query + Duration::from_millis(20));
  kitty.write(KITTY_ANSWER);
  let mark = kitty.mark();
  kitty.wait_from(mark, KITTY_FLAGS_PUSH, "the kitty flags push");
  EarlyTypingHarness::sleep_until(t_query + Duration::from_millis(80));
  kitty.write(EARLY_KEY);
  let latency = kitty
    .time_until_painted_since(EARLY_KEY, Duration::from_secs(5))
    .expect("the post-answer key rendered");
  assert!(
    latency < EARLY_KEY_BOUND,
    "the post-answer key rendered in {latency:?} — the answered-terminal \
         path regressed"
  );
  kitty.assert_query_count(1);
  kitty.finish();

  let mut da1 = EarlyTypingHarness::start();
  let t_query = da1
    .chunk_time_of(KITTY_QUERY)
    .expect("the kitty capability query is on the wire");
  EarlyTypingHarness::sleep_until(t_query + Duration::from_millis(20));
  da1.write(DA1_ANSWER);
  EarlyTypingHarness::sleep_until(t_query + Duration::from_millis(500));
  da1.drain_until_quiet(10);
  assert!(
    !contains(&da1.output(), KITTY_FLAGS_PUSH),
    "a DA1-only answer pushed the kitty flags — the early-exit contract \
         broke: the terminal proved itself non-kitty"
  );
  EarlyTypingHarness::sleep_until(t_query + Duration::from_millis(520));
  da1.write(EARLY_KEY);
  let latency = da1
    .time_until_painted_since(EARLY_KEY, Duration::from_secs(5))
    .expect("the post-DA1 key rendered");
  assert!(
    latency < EARLY_KEY_BOUND,
    "the post-DA1 key rendered in {latency:?}"
  );
  da1.assert_query_count(1);
  da1.finish();
}

struct EarlyTypingHarness {
  child: Child,
  _server: std::thread::JoinHandle<()>,
  master: LedgerReader,
}

impl EarlyTypingHarness {
  fn start() -> EarlyTypingHarness {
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

    let child = spawn_child(&socket, &pty.slave);
    std::mem::forget(dir);
    EarlyTypingHarness {
      child,
      _server: server,
      master: LedgerReader::new(pty.master),
    }
  }

  fn mark(&self) -> usize {
    self.master.mark()
  }

  fn write(&mut self, payload: &[u8]) {
    self.master.write(payload);
  }

  fn output(&self) -> Vec<u8> {
    self.master.output.clone()
  }

  fn drain_until_quiet(&mut self, quiet_polls: usize) {
    self.master.drain_until_quiet(quiet_polls);
  }

  fn wait_from(&mut self, mark: usize, needle: &[u8], what: &str) {
    self.master.wait_from(mark, needle, what);
  }

  fn chunk_time_of(&mut self, needle: &[u8]) -> Option<Instant> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
      self.master.drain_once();
      if let Some(at) = self.master.time_of(needle) {
        return Some(at);
      }
      if Instant::now() > deadline {
        return None;
      }
      std::thread::sleep(Duration::from_millis(2));
    }
  }

  fn time_until_painted_since(&mut self, needle: &[u8], bound: Duration) -> Option<Duration> {
    let pre = self.master.output.len();
    let start = Instant::now();
    let deadline = start + bound;
    loop {
      self.master.drain_once();
      if find_subsequence(&self.master.output[pre..], needle).is_some() {
        return Some(start.elapsed());
      }
      if Instant::now() > deadline {
        return None;
      }
      std::thread::sleep(Duration::from_millis(2));
    }
  }

  fn sleep_until(target: Instant) {
    loop {
      let now = Instant::now();
      if now >= target {
        return;
      }
      let left = target.saturating_duration_since(now);
      if left > Duration::from_millis(5) {
        let nap = left
          .checked_sub(Duration::from_millis(4))
          .unwrap_or(Duration::ZERO);
        std::thread::sleep(nap);
      } else {
        std::hint::spin_loop();
      }
    }
  }

  fn assert_query_count(&mut self, expected: usize) {
    self.master.drain_once();
    let count = find_subsequence_all(&self.master.output, KITTY_QUERY).len();
    assert_eq!(
      count, expected,
      "the capability query count broke the once-per-process contract"
    );
  }

  fn finish(mut self) {
    let _ = self.child.kill();
    let _ = self.child.wait();
  }
}

impl Drop for EarlyTypingHarness {
  fn drop(&mut self) {
    let _ = self.child.kill();
    let _ = self.child.wait();
  }
}

struct LedgerReader {
  file: std::fs::File,
  output: Vec<u8>,
  chunks: Vec<(Instant, usize)>,
}

impl LedgerReader {
  fn new(master: OwnedFd) -> LedgerReader {
    let fd = master.as_raw_fd();
    fcntl(fd, F_SETFL(OFlag::O_NONBLOCK)).expect("pty master non-blocking");
    LedgerReader {
      file: master.into(),
      output: Vec::new(),
      chunks: Vec::new(),
    }
  }

  fn mark(&self) -> usize {
    self.output.len()
  }

  fn write(&mut self, payload: &[u8]) {
    self.file.write_all(payload).expect("write to the pty");
  }

  fn drain_once(&mut self) {
    let mut buffer = [0u8; 8192];
    match self.file.read(&mut buffer) {
      Ok(0) | Err(_) => {}
      Ok(n) => {
        self.output.extend_from_slice(&buffer[..n]);
        let at = Instant::now();
        self.chunks.push((at, self.output.len()));
      }
    }
  }

  fn drain_until_quiet(&mut self, quiet_polls: usize) {
    let mut quiet = 0;
    while quiet < quiet_polls {
      let before = self.output.len();
      self.drain_once();
      if self.output.len() == before {
        quiet += 1;
      } else {
        quiet = 0;
      }
      std::thread::sleep(Duration::from_millis(25));
    }
  }

  fn time_of(&self, needle: &[u8]) -> Option<Instant> {
    let at = find_subsequence(&self.output, needle)?;
    self
      .chunks
      .iter()
      .find(|(_, end)| *end > at)
      .map(|(at_chunk, _)| *at_chunk)
  }

  fn wait_from(&mut self, mark: usize, needle: &[u8], what: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
      if find_subsequence(&self.output[mark..], needle).is_some() {
        return;
      }
      self.drain_once();
      if Instant::now() > deadline {
        let text = String::from_utf8_lossy(&self.output[mark..]);
        panic!("timeout waiting for {what} (needle {needle:?}); pty tail:\n{text}");
      }
      std::thread::sleep(Duration::from_millis(20));
    }
  }
}

fn spawn_child(socket: &Path, slave: &OwnedFd) -> Child {
  let mut command = Command::new(std::env::current_exe().expect("test binary"));
  command
    .arg("--exact")
    .arg("early_typing_child_mode")
    .env(CHILD_SOCKET_ENV, socket)
    .env_remove("TMUX")
    .stdin(slave_as_stdio(slave))
    .stdout(slave_as_stdio(slave))
    .stderr(slave_as_stdio(slave));
  command.spawn().expect("spawn pty child")
}

fn slave_as_stdio(slave: &OwnedFd) -> Stdio {
  slave.try_clone().expect("clone pty slave").into()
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
    for stream in self.listener.incoming() {
      match stream {
        Ok(stream) => Self::serve_connection(stream),
        Err(_) => return,
      }
    }
  }

  fn serve_connection(stream: std::os::unix::net::UnixStream) {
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
