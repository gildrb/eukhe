#![allow(
  clippy::large_futures,
  clippy::too_many_lines,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]

#[path = "support/ctty.rs"]
mod ctty;
#[path = "terminal_state_differential_e2e/harness.rs"]
#[allow(dead_code)]
mod harness;
#[path = "terminal_state_differential_e2e/ledger.rs"]
#[allow(dead_code)]
mod ledger;

use std::os::fd::OwnedFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use nix::pty::{openpty, Winsize};
use nix::sys::signal::{kill, Signal};
use nix::sys::wait::{waitpid, WaitPidFlag, WaitStatus};
use nix::unistd::Pid;

use harness::{ChildSpec, DifferentialHarness, PtyReader, Termios};

const KITTY_FLAGS_PUSH: &[u8] = b"\x1b[>7u";
const KITTY_QUERY: &[u8] = b"\x1b[?u";
const KITTY_ANSWER: &[u8] = b"\x1b[?7u\x1b[?62;c";
const CHILD_MODE_ENV: &str = "EUKHE_TERMIOS_CHILD_MODE";
const CHILD_SOCKET_ENV: &str = "EUKHE_TERMIOS_CHILD_SOCKET";
const CHILD_TERM: &str = "xterm-256color";
const EXIT_TAIL: &[u8] = b"\x1b[?2026l\x1b[0m";
const CTRL_S: u8 = 0x13;
const CHILD_PREMOUNT_GATE_ENV: &str = "EUKHE_TERMIOS_PREMOUNT_GATE";
const PREMOUNT_MARKER: &[u8] = b"termios-premount-gate\r\n";

#[test]
fn diff_chat_child_mode() {
  let Some(socket) = std::env::var(CHILD_SOCKET_ENV).ok() else {
    return;
  };
  harness::enter_child_session();
  if std::env::var(CHILD_PREMOUNT_GATE_ENV).is_ok() {
    std::io::Write::write_all(&mut std::io::stdout(), PREMOUNT_MARKER).expect("the gate marker");
    std::io::Write::flush(&mut std::io::stdout()).expect("flush the gate marker");
    let mut released = [0u8; 8];
    let read = nix::unistd::read(0, &mut released);
    assert!(
      matches!(read, Ok(count) if count > 0),
      "the gate release never arrived on stdin"
    );
  }
  let options = harness::child_options(PathBuf::from(socket));
  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let _ = runtime
    .block_on(eukhe_tui::interactive::run_interactive(
      options,
      eukhe_tui::interactive::UiMode::Terminal,
    ))
    .expect("the chat surface ran");
  harness::quiet_child_epilogue();
}

#[test]
fn diff_view_child_mode() {
  let Some(socket) = std::env::var(CHILD_SOCKET_ENV).ok() else {
    return;
  };
  harness::enter_child_session();
  let options = harness::view_options(PathBuf::from(socket), None);
  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let view = runtime.block_on(eukhe_tui::agents_view::run_agents_view(
    options,
    eukhe_tui::agents_view::AgentsViewUiMode::Terminal,
    None,
  ));
  if let Ok(view) = view {
    if let Some(link) = view.link {
      link.close();
    }
  }
  harness::quiet_child_epilogue();
}

fn pty_slave_path(master: &std::fs::File) -> PathBuf {
  let name = rustix::pty::ptsname(master, Vec::new())
    .expect("the harness could not resolve the pty slave path");
  PathBuf::from(String::from_utf8_lossy(name.as_bytes()).into_owned())
}

fn assert_no_process_holds_the_pty(master: &std::fs::File, context: &str) {
  let slave = pty_slave_path(master);
  let self_pid = std::process::id();
  let mut holders = Vec::new();
  for entry in std::fs::read_dir("/proc").expect("the sandbox mounts /proc") {
    let Ok(entry) = entry else {
      continue;
    };
    let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
      continue;
    };
    if pid == self_pid {
      continue;
    }
    let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
      continue;
    };
    for fd in fds.flatten() {
      if let Ok(link) = std::fs::read_link(fd.path()) {
        if link == slave {
          holders.push(pid);
        }
      }
    }
  }
  assert!(
    holders.is_empty(),
    "{context}: processes still hold the pty slave {} after the exit: \
         {holders:?} — a TUI child leaked the terminal fd",
    slave.display()
  );
}

fn assert_the_shell_flows(master: &mut PtyReader, context: &str) {
  let mark = master.mark();
  master.write(b"flow-probe\r");
  master.wait_from(
    mark,
    b"flow-probe",
    &format!("{context}: the handed-back tty still flows (no Ctrl+S stop state)"),
  );
}

fn assert_the_handback_is_whole(harness: &mut DifferentialHarness, context: &str) {
  harness.assert_terminal_state_restored(context);
  #[cfg(target_os = "linux")]
  {
    assert_no_process_holds_the_pty(&harness.master.file, context);
    assert_the_shell_flows(&mut harness.master, context);
  }
}

#[test]
fn a_full_session_with_a_mid_session_ctrl_s_exits_whole() {
  let _lock = harness::harness_lock();
  let mut harness = DifferentialHarness::start(&ChildSpec::new("chat"));
  assert!(
    harness.before.input_flow_control_on(),
    "the pre-launch pty must run software flow control for the flow probe to mean anything"
  );
  harness.answer_kitty_query();
  harness.wait_from_start(b"row 0", "the attach snapshot rendered");

  let mark = harness.mark();
  harness.write(&[CTRL_S]);
  harness.drain_until_quiet(4);
  harness.write(&[CTRL_S]);

  harness.write(b"/exit\r");
  harness.wait_from(mark, EXIT_TAIL, "the parity exit wrote the restore tail");
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(exit, Some(0), "the child exited cleanly through /exit");

  assert_the_handback_is_whole(&mut harness, "the full-session exit");
}

#[test]
fn a_launch_on_a_ctrl_s_stopped_tty_flows_and_exits_whole() {
  let _lock = harness::harness_lock();
  let mut harness =
    DifferentialHarness::start(&ChildSpec::new("chat").env(CHILD_PREMOUNT_GATE_ENV, "1"));
  assert!(
    harness.before.input_flow_control_on(),
    "the pre-launch pty must run software flow control for the stop to arm"
  );
  harness.wait_from_start(
    &PREMOUNT_MARKER[..PREMOUNT_MARKER.len().saturating_sub(2)],
    "the pre-mount gate marker",
  );
  harness.write(&[CTRL_S]);
  harness.write(b"arm");
  let arm_mark = harness.mark();
  let deadline = Instant::now() + Duration::from_millis(300);
  let mut armed = true;
  while Instant::now() < deadline {
    std::thread::sleep(Duration::from_millis(30));
    harness.drain_until_quiet(1);
    if !harness.output()[arm_mark..].is_empty() {
      armed = false;
      break;
    }
  }
  assert!(
        armed,
        "the Ctrl+S write did not arm the output stop (the cooked-tty echo came back: {:?}); the route cannot prove the lift",
        String::from_utf8_lossy(&harness.output()[arm_mark..])
    );
  harness.write(b"\r\n");
  harness.answer_kitty_query();
  harness.wait_from_start(
    b"row 0",
    "the attach snapshot rendered despite the pre-mount stop",
  );

  let mark = harness.mark();
  harness.write(b"/exit\r");
  harness.wait_from(mark, EXIT_TAIL, "the parity exit wrote the restore tail");
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(exit, Some(0), "the child exited cleanly through /exit");

  assert_the_handback_is_whole(&mut harness, "the stopped-tty launch exit");
}

#[test]
fn the_agents_view_exit_exits_whole() {
  let _lock = harness::harness_lock();
  let mut harness = DifferentialHarness::start(&ChildSpec::new("view"));
  assert!(
    harness.before.input_flow_control_on(),
    "the pre-launch pty must run software flow control for the flow probe to mean anything"
  );
  harness.answer_kitty_query();
  harness.wait_from_start(b"Search sessions", "the agents view mounts");

  let mark = harness.mark();
  harness.write(&[CTRL_S]);
  harness.drain_until_quiet(4);
  harness.write(b"\x1b[27u");
  harness.wait_from(mark, EXIT_TAIL, "the view's exit released the terminal");
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(
    exit,
    Some(0),
    "the child exited cleanly through the view exit"
  );

  assert_the_handback_is_whole(&mut harness, "the agents-view exit");
}

fn stop_capable_runner() -> bool {
  if nix::unistd::tcgetpgrp(std::io::stdin()).is_err() {
    eprintln!(
      "no controlling-terminal session on the runner (tcgetpgrp(fd 0) \
             failed); skipping the suspend-cycle route — it drives a real \
             stop/continue cycle"
    );
    return false;
  }
  let mut probe = Command::new("sleep")
    .arg("10")
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .expect("spawn the stop-capability probe");
  let pid = Pid::from_raw(probe.id() as i32);
  let capable = stop_observed(pid);
  let _ = kill(pid, Signal::SIGKILL);
  let _ = probe.wait();
  if !capable {
    eprintln!(
      "SIGTSTP does not stop processes on this runner (the sandbox \
             neutralizes job-control stops); skipping the suspend-cycle \
             route — its stop window cannot be entered"
    );
  }
  capable
}

fn stop_observed(pid: Pid) -> bool {
  if kill(pid, Signal::SIGTSTP).is_err() {
    return false;
  }
  let deadline = Instant::now() + Duration::from_secs(2);
  loop {
    match waitpid(pid, Some(WaitPidFlag::WNOHANG | WaitPidFlag::WUNTRACED)) {
      Ok(WaitStatus::Stopped(_, _)) => return true,
      Ok(WaitStatus::Exited(..)) => return false,
      _ if Instant::now() > deadline => return false,
      _ => std::thread::sleep(Duration::from_millis(25)),
    }
  }
}

struct SuspendCycleHarness {
  child: Child,
  master: PtyReader,
  before: Termios,
  _socket_dir: tempfile::TempDir,
  _server: Option<std::thread::JoinHandle<()>>,
}

impl SuspendCycleHarness {
  fn start() -> SuspendCycleHarness {
    let dir = tempfile::TempDir::new().expect("temp dir");
    let socket = dir.path().join("tui.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).expect("bind mock socket");
    let server = std::thread::spawn({
      let listener = listener.try_clone().expect("clone mock listener");
      move || {
        harness::MockSupervisor::serve(&listener, &[], &std::sync::atomic::AtomicBool::new(false));
      }
    });
    drop(listener);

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
    harness::restart_output_only_on_xon(&pty.master);
    let before = Termios::capture(&pty.master);
    let child = spawn_group_child(&socket, &pty.slave);
    SuspendCycleHarness {
      child,
      master: PtyReader::new(pty.master),
      before,
      _socket_dir: dir,
      _server: Some(server),
    }
  }
}

impl Drop for SuspendCycleHarness {
  fn drop(&mut self) {
    let _ = self.child.kill();
    let _ = self.child.wait();
  }
}

fn spawn_group_child(socket: &Path, slave: &OwnedFd) -> Child {
  let mut command = Command::new(std::env::current_exe().expect("test binary"));
  command
    .arg("--exact")
    .arg("diff_chat_child_mode")
    .env(CHILD_SOCKET_ENV, socket)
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
    .stdin(slave_as_stdio(slave))
    .stdout(slave_as_stdio(slave))
    .stderr(slave_as_stdio(slave))
    .process_group(0);
  command.spawn().expect("spawn the suspend-cycle child")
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

fn wait_for_exit(child: &mut Child, what: &str) {
  let deadline = Instant::now() + Duration::from_secs(20);
  loop {
    if let Some(status) = child.try_wait().expect("wait the child") {
      assert_eq!(status.code(), Some(0), "{what}: the child exited cleanly");
      return;
    }
    assert!(
      Instant::now() < deadline,
      "{what}: the child did not exit in time"
    );
    std::thread::sleep(Duration::from_millis(25));
  }
}

#[test]
fn a_suspend_cycle_with_a_ctrl_s_in_the_stopped_window_never_stops_the_shell() {
  if !stop_capable_runner() {
    return;
  }
  if let Err(error) = nix::unistd::setsid() {
    panic!("the harness could not start a fresh session: {error}");
  }
  let _lock = harness::harness_lock();

  let mut harness = SuspendCycleHarness::start();
  assert!(
    harness.before.input_flow_control_on(),
    "the pre-launch pty must run software flow control for the stop to arm"
  );
  harness
    .master
    .wait_from(0, KITTY_QUERY, "the first mount's kitty query");
  harness.master.write(KITTY_ANSWER);
  harness
    .master
    .wait_from(0, KITTY_FLAGS_PUSH, "the kitty flags push");
  harness
    .master
    .wait_from(0, b"row 0", "the attach snapshot rendered");

  let child_id = harness.child.id();
  harness.master.write(&[0x1a]);
  wait_for_stopped(child_id, "the app.suspend cycle stopped the group");

  harness.master.write(&[CTRL_S]);

  harness.master.drain_until_quiet(8);
  let mark_resume = harness.master.mark();
  kill(Pid::from_raw(child_id as i32), Signal::SIGCONT).expect("SIGCONT");
  harness.master.write(b"hi");
  harness.master.wait_from(
    mark_resume,
    b"hi",
    "the resumed surface flows (the output stop did not survive the resume)",
  );

  let mark = harness.master.mark();
  harness.master.write(b"/exit\r");
  harness
    .master
    .wait_from(mark, EXIT_TAIL, "the parity exit wrote the restore tail");
  wait_for_exit(&mut harness.child, "the post-suspend exit");

  harness.master.drain_until_quiet(10);
  let after = Termios::capture(&harness.master.file);
  assert!(
    harness.before.delta_is_empty(&after),
    "the suspend-cycle exit changed the pty's termios: before {} after {}",
    harness.before.describe(),
    after.describe()
  );
  let context = "the suspend-cycle exit";
  assert_no_process_holds_the_pty(&harness.master.file, context);
  assert_the_shell_flows(&mut harness.master, context);
}
