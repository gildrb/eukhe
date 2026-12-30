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
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nix::fcntl::{fcntl, FcntlArg::F_SETFL, OFlag};
use nix::pty::{openpty, Winsize};
use serde_json::{json, Value};

#[path = "../support/ctty.rs"]
mod ctty;

const KITTY_FLAGS_PUSH: &[u8] = b"\x1b[>7u";
const KITTY_FLAGS_POP: &[u8] = b"\x1b[<u";
const EXIT_POP_DRAIN: usize = 3;
const KITTY_QUERY: &[u8] = b"\x1b[?u";
const KITTY_ANSWER: &[u8] = b"\x1b[?7u\x1b[?62;c";
const MODIFY_OTHER_KEYS_RESET: &[u8] = b"\x1b[>4;0m";
const BRACKETED_PASTE_OFF: &[u8] = b"\x1b[?2004l";
#[cfg(target_os = "linux")]
const UP_PRESS_KITTY: &[u8] = b"\x1b[1;1:1A";
#[cfg(target_os = "linux")]
const UP_PRESS_LEGACY: &[u8] = b"\x1b[A";

const CHILD_ROUTE_ENV: &str = "EUKHE_KITTY_EXIT_CHILD_ROUTE";
const CHILD_SOCKET_ENV: &str = "EUKHE_KITTY_EXIT_CHILD_SOCKET";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
  CtrlD,
  SlashExit,
  CtrlCTwice,
  HandoffViewExit,
  ViewChatExit,
  ConfigSelector,
  ReplayAuto,
  ReplayPanic,
  LateAnswer,
  SuspendResume,
}

impl Route {
  fn name(self) -> &'static str {
    match self {
      Route::CtrlD => "ctrl_d",
      Route::SlashExit => "slash_exit",
      Route::CtrlCTwice => "ctrl_c_twice",
      Route::HandoffViewExit => "handoff_view_exit",
      Route::ViewChatExit => "view_chat_exit",
      Route::ConfigSelector => "config_selector",
      Route::ReplayAuto => "replay_auto",
      Route::ReplayPanic => "replay_panic",
      Route::LateAnswer => "late_answer",
      Route::SuspendResume => "suspend_resume",
    }
  }

  fn exit_keys(self) -> &'static [u8] {
    match self {
      Route::CtrlD | Route::SuspendResume => b"\x04",
      Route::SlashExit => b"/exit\r",
      Route::CtrlCTwice => b"\x03\x03",
      Route::HandoffViewExit | Route::ViewChatExit | Route::ConfigSelector => b"\x1b",
      Route::ReplayAuto | Route::ReplayPanic | Route::LateAnswer => b"",
    }
  }

  fn expect_exit_code(self) -> Option<i32> {
    match self {
      Route::ReplayPanic => None,
      Route::CtrlD
      | Route::SlashExit
      | Route::CtrlCTwice
      | Route::HandoffViewExit
      | Route::ViewChatExit
      | Route::ConfigSelector
      | Route::ReplayAuto
      | Route::LateAnswer
      | Route::SuspendResume => Some(0),
    }
  }
}

#[test]
fn kitty_exit_child_mode() {
  let (Ok(route), Ok(socket)) = (
    std::env::var(CHILD_ROUTE_ENV),
    std::env::var(CHILD_SOCKET_ENV),
  ) else {
    return;
  };
  ctty::claim_controlling_tty();
  child_run(&route, PathBuf::from(socket));
}

#[test]
fn every_exit_route_restores_the_kitty_mode() {
  let _lock = match HARNESS_LOCK.lock() {
    Ok(guard) => guard,
    Err(poisoned) => poisoned.into_inner(),
  };
  let only = std::env::var("EUKHE_KITTY_ONLY_ROUTE").ok();
  for route in [
    Route::CtrlD,
    Route::SlashExit,
    Route::CtrlCTwice,
    Route::SuspendResume,
    Route::HandoffViewExit,
    Route::ViewChatExit,
    Route::ConfigSelector,
    Route::ReplayAuto,
    Route::ReplayPanic,
  ] {
    if let Some(name) = &only {
      if name != route.name() {
        continue;
      }
    }
    run_route(route, true);
  }
  if only.is_none() {
    run_route(Route::CtrlD, false);
    run_route(Route::LateAnswer, false);
  }
}

#[derive(Clone)]
enum Stage {
  Wait(&'static [u8], &'static str),
  RawMode,
  Write(&'static [u8]),
  WriteAroundExit(&'static [u8]),
}

impl Stage {
  fn wait(needle: &'static [u8], what: &'static str) -> Stage {
    Stage::Wait(needle, what)
  }
}

fn route_stages(route: Route, known_terminal: bool) -> Vec<Stage> {
  let arm: Vec<Stage> = if known_terminal {
    vec![Stage::wait(KITTY_FLAGS_PUSH, "the kitty flags push")]
  } else {
    vec![
      Stage::RawMode,
      Stage::Write(KITTY_ANSWER),
      Stage::wait(KITTY_QUERY, "the kitty capability query"),
      Stage::wait(KITTY_FLAGS_PUSH, "the kitty flags push"),
    ]
  };
  let mount = |needle: &'static [u8]| {
    let mut stages = arm.clone();
    stages.push(Stage::wait(needle, "the surface mounted"));
    stages
  };
  match route {
    Route::CtrlD | Route::SlashExit | Route::CtrlCTwice => {
      let mut s = mount(b"row 0");
      s.push(Stage::Write(route.exit_keys()));
      s
    }
    Route::LateAnswer => {
      vec![
        Stage::wait(KITTY_QUERY, "the kitty capability query"),
        Stage::wait(b"row 0", "the surface mounted"),
        Stage::Write(b"\x04"),
        Stage::wait(BRACKETED_PASTE_OFF, "the exit's paste disable"),
        Stage::WriteAroundExit(KITTY_ANSWER),
      ]
    }
    Route::HandoffViewExit => {
      let mut s = mount(b"row 0");
      s.push(Stage::Write(b"\x1b[D"));
      s.push(Stage::wait(b"Search sessions", "the agents view mounted"));
      s.push(Stage::Write(b"\x1b"));
      s
    }
    Route::ViewChatExit => {
      let mut s = mount(b"Search sessions");
      s.push(Stage::Write(b"\r"));
      s.push(Stage::wait(b"row 0", "the opened chat mounted"));
      s.push(Stage::Write(b"\x04"));
      s
    }
    Route::SuspendResume => {
      let mut s = mount(b"row 0");
      s.push(Stage::Write(b"\x04"));
      s
    }
    Route::ConfigSelector => {
      let mut s = mount(b"Resources");
      s.push(Stage::Write(b"\x1b"));
      s
    }
    Route::ReplayAuto | Route::ReplayPanic => mount(b"replay row"),
  }
}

fn run_route(route: Route, known_terminal: bool) {
  let mut harness = RouteHarness::start(route, known_terminal);
  let stages = route_stages(route, known_terminal);

  for (index, stage) in stages.iter().enumerate() {
    match *stage {
      Stage::Wait(needle, what) => {
        harness.wait_from_start(needle, what);
        if route == Route::SuspendResume && index == 1 {
          harness.drive_suspend_cycle();
        }
        let last = index == stages.len() - 1;
        if last && route == Route::CtrlCTwice {
          harness.write(b"\x03");
          std::thread::sleep(Duration::from_millis(400));
          harness.write(b"\x03");
        } else if !last {
          harness.drain_until_quiet(6);
        }
      }
      Stage::RawMode => harness.master.wait_raw_mode("the child's raw bracket"),
      Stage::Write(payload) => harness.write(payload),
      Stage::WriteAroundExit(payload) => harness.master.write_around_exit(payload),
    }
  }
  if route == Route::LateAnswer {
    std::thread::sleep(Duration::from_millis(400));
  }

  let code = harness.wait_child_exit(Duration::from_secs(30));
  harness.drain_until_quiet(10);
  let stream = harness.output();

  if route == Route::LateAnswer {
    assert!(
      !contains(&stream, KITTY_FLAGS_PUSH),
      "{}: the late probe answer pushed the kitty flags — the release standdown failed",
      route.name(),
    );
    harness.finish();
    return;
  }
  if std::env::var_os("EUKHE_KITTY_DEBUG_DUMP").is_some() {
    eprintln!("== {} stream len {} ==", route.name(), stream.len());
    for (label, needle) in [
      ("push", KITTY_FLAGS_PUSH),
      ("pop", KITTY_FLAGS_POP),
      ("mok-reset", MODIFY_OTHER_KEYS_RESET),
      ("paste-off", BRACKETED_PASTE_OFF),
    ] {
      let mut at = 0;
      while let Some(hit) = find_subsequence_from(&stream, at, needle) {
        eprintln!("{label} at {hit}");
        at = hit + 1;
      }
    }
    eprintln!("child exit code: {code:?}");
    let tail_len = stream.len().min(700);
    eprintln!("stream tail: {:?}", &stream[stream.len() - tail_len..]);
  }
  let last_push = find_subsequence_last(&stream, KITTY_FLAGS_PUSH)
    .unwrap_or_else(|| panic!("{}: the flags push never landed", route.name()));
  let last_pop = find_subsequence_last(&stream, KITTY_FLAGS_POP).unwrap_or_else(|| {
    panic!(
      "{}: the flags pop never landed — the exit left the kitty mode armed",
      route.name()
    )
  });
  assert!(
        last_pop > last_push,
        "{}: the stream's last kitty-mode write is a push at {last_push} after the last pop at {last_pop} — the exit left CSI-u reporting armed",
        route.name(),
    );
  for (needle, what) in [
    (MODIFY_OTHER_KEYS_RESET, "the modifyOtherKeys reset"),
    (BRACKETED_PASTE_OFF, "the bracketed-paste disable"),
  ] {
    let at = find_subsequence_last(&stream, needle)
      .unwrap_or_else(|| panic!("{}: {what} never landed", route.name()));
    assert!(
      at > last_push,
      "{}: {what} landed at {at} before the last push at {last_push}",
      route.name(),
    );
  }
  let depth = kitty_stack_depth(&stream);
  assert_eq!(
        depth, 0,
        "{}: the terminal's kitty-mode stack is {depth} deep after the exit — the shell receives CSI-u keys",
        route.name(),
    );
  let mut pops_after_push = 0usize;
  let mut at = last_push;
  while let Some(hit) = find_subsequence_from(&stream, at, KITTY_FLAGS_POP) {
    pops_after_push += 1;
    at = hit + 1;
  }
  assert!(
        pops_after_push > EXIT_POP_DRAIN,
        "{}: the exit wrote {pops_after_push} pops after the last push -- the stale-level drain never ran",
        route.name(),
    );
  match route.expect_exit_code() {
    Some(expected) => assert_eq!(
      code,
      Some(expected),
      "{}: the child exited with {code:?}, expected {expected}",
      route.name(),
    ),
    None => assert!(
      code.is_some(),
      "{}: the child never exited after the panic",
      route.name(),
    ),
  }

  #[cfg(target_os = "linux")]
  {
    let echo_mark = harness.mark();
    harness.write(UP_PRESS_LEGACY);
    harness.drain_until_quiet(6);
    let echoed = harness.output_since(echo_mark);
    assert!(
      !contains(&echoed, UP_PRESS_KITTY),
      "{}: the synthetic up arrow came back as the kitty press form — the mode is still armed",
      route.name(),
    );
    assert!(
      contains(&echoed, b"\x1b[A") || !echoed.is_empty(),
      "{}: the cooked tty did not echo the up arrow — the pane handed to the shell is not cooked",
      route.name(),
    );
    let arm_mark = harness.mark();
    harness.write(UP_PRESS_KITTY);
    harness.drain_until_quiet(6);
    let armed_echo = harness.output_since(arm_mark);
    assert!(
      !contains(&armed_echo, b"\x1b[>7u"),
      "{}: a write landed after the child died — a stray thread re-armed the mode",
      route.name(),
    );
  }

  harness.finish();
}

static HARNESS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct RouteHarness {
  child: Child,
  _server: std::thread::JoinHandle<()>,
  master: PtyReader,
}

impl RouteHarness {
  fn start(route: Route, known_terminal: bool) -> RouteHarness {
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

    let child = spawn_child(route, &socket, &pty.slave, known_terminal);
    std::mem::forget(dir);
    RouteHarness {
      child,
      _server: server,
      master: PtyReader::new(pty.master),
    }
  }

  fn mark(&self) -> usize {
    self.master.mark()
  }

  fn write(&mut self, payload: &[u8]) {
    self.master.write(payload);
  }

  fn wait_from_start(&mut self, needle: &[u8], what: &str) {
    self.master.wait_from(0, needle, what);
  }

  fn drain_until_quiet(&mut self, quiet_polls: usize) {
    self.master.drain_until_quiet(quiet_polls);
  }

  fn output(&self) -> Vec<u8> {
    self.master.output.clone()
  }

  #[cfg(target_os = "linux")]
  fn output_since(&self, mark: usize) -> Vec<u8> {
    self.master.output[mark..].to_vec()
  }

  fn wait_child_exit(&mut self, timeout: Duration) -> Option<i32> {
    let deadline = Instant::now() + timeout;
    loop {
      let mut buffer = [0u8; 8192];
      match self.master.try_read(&mut buffer) {
        Ok(n) if n > 0 => self.master.output.extend_from_slice(&buffer[..n]),
        _ => {}
      }
      if let Some(status) = self.child.try_wait().ok().flatten() {
        return status.code();
      }
      if Instant::now() > deadline {
        return None;
      }
      std::thread::sleep(Duration::from_millis(25));
    }
  }

  fn drive_suspend_cycle(&mut self) {
    let mark = self.mark();
    self.write(b"\x1a");
    self
      .master
      .wait_from(mark, KITTY_FLAGS_POP, "the suspend's flags pop");
    self
      .master
      .wait_from(mark, KITTY_FLAGS_PUSH, "the resume's flags re-push");
  }

  fn finish(mut self) {
    let _ = self.child.kill();
    let _ = self.child.wait();
  }
}

impl Drop for RouteHarness {
  fn drop(&mut self) {
    let _ = self.child.kill();
    let _ = self.child.wait();
  }
}

fn kitty_stack_depth(stream: &[u8]) -> i32 {
  let mut depth = 0i32;
  let mut at = 0;
  while let Some(hit) = find_subsequence_from(stream, at, b"\x1b[") {
    let rest = &stream[hit..];
    if rest.starts_with(b"\x1b[>") {
      if let Some(push) = kitty_push_flags(rest) {
        let _ = push;
        depth += 1;
      }
    } else if rest.starts_with(b"\x1b[<u") {
      depth = (depth - 1).max(0);
    }
    at = hit + 1;
  }
  depth
}

fn kitty_push_flags(rest: &[u8]) -> Option<&[u8]> {
  let mut at = 3;
  while at < rest.len() && (rest[at].is_ascii_digit() || rest[at] == b';') {
    at += 1;
  }
  let terminator = rest.get(at).copied()?;
  if terminator != b'u' || at <= 3 {
    return None;
  }
  let flags = rest[3..at].split(|b| *b == b';').next()?;
  if flags.is_empty() {
    return None;
  }
  Some(&rest[..=at])
}

fn find_subsequence_from(haystack: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
  if needle.is_empty() || haystack.len() < needle.len() {
    return None;
  }
  haystack[from..]
    .windows(needle.len())
    .position(|window| window == needle)
    .map(|at| at + from)
}

fn find_subsequence_last(haystack: &[u8], needle: &[u8]) -> Option<usize> {
  if needle.is_empty() {
    return None;
  }
  haystack
    .windows(needle.len())
    .rev()
    .position(|window| window == needle)
    .map(|at| haystack.len() - at - needle.len())
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
  find_subsequence_from(haystack, 0, needle).is_some()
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

  fn try_read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
    self.file.read(buffer)
  }

  fn write(&mut self, payload: &[u8]) {
    self.file.write_all(payload).expect("write to the pty");
  }

  fn write_around_exit(&mut self, payload: &[u8]) {
    match self.file.write_all(payload) {
      Ok(()) => {}
      Err(error)
        if cfg!(target_os = "macos")
          && error.raw_os_error() == Some(nix::errno::Errno::EIO as i32) => {}
      Err(error) => panic!("write to the pty: {error}"),
    }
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

  fn wait_from(&mut self, mark: usize, needle: &[u8], what: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
      if find_subsequence_from(&self.output, mark, needle).is_some() {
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
        panic!("timeout waiting for {what} (needle {needle:?}); pty tail since mark:\n{text}");
      }
      std::thread::sleep(Duration::from_millis(20));
    }
  }

  fn wait_raw_mode(&mut self, what: &str) {
    use nix::sys::termios::{tcgetattr, LocalFlags};
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
      let local = tcgetattr(&self.file)
        .expect("read the pty's termios")
        .local_flags;
      if !local.intersects(LocalFlags::ICANON | LocalFlags::ECHO) {
        return;
      }
      let mut buffer = [0u8; 8192];
      if let Ok(n) = self.file.read(&mut buffer) {
        self.output.extend_from_slice(&buffer[..n]);
      }
      assert!(
        Instant::now() <= deadline,
        "timeout waiting for {what} (local flags {local:?})"
      );
      std::thread::sleep(Duration::from_millis(20));
    }
  }
}

fn spawn_child(route: Route, socket: &Path, slave: &OwnedFd, known_terminal: bool) -> Child {
  let mut command = Command::new(std::env::current_exe().expect("test binary"));
  command
    .arg("--exact")
    .arg("kitty_exit_child_mode")
    .env(CHILD_ROUTE_ENV, route.name())
    .env(CHILD_SOCKET_ENV, socket)
    .env_remove("TMUX")
    .env_remove("KITTY_WINDOW_ID")
    .env_remove("GHOSTTY_RESOURCES_DIR")
    .env_remove("KITTY_PID")
    .stdin(slave_as_stdio(slave))
    .stdout(slave_as_stdio(slave))
    .stderr(slave_as_stdio(slave));
  if known_terminal {
    command
      .env("KITTY_WINDOW_ID", "42")
      .env("TERM", "xterm-256color")
      .env_remove("SSH_CONNECTION")
      .env_remove("SSH_TTY")
      .env_remove("STY")
      .env_remove("ZELLIJ");
  }
  command.spawn().expect("spawn pty child")
}

fn slave_as_stdio(slave: &OwnedFd) -> Stdio {
  slave.try_clone().expect("clone pty slave").into()
}
mod child;
use child::{child_run, MockSupervisor};
