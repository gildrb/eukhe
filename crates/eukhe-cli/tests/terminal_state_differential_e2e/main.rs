#![allow(
  clippy::large_futures,
  clippy::cast_possible_truncation,
  clippy::cast_possible_wrap,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss,
  clippy::too_many_lines
)]

#[path = "../support/ctty.rs"]
mod ctty;
mod harness;
mod ledger;

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use harness::{
  child_options, enter_child_session, find_subsequence, harness_lock, quiet_child_epilogue,
  spawn_child, view_options, ChildSession, ChildSpec, DifferentialHarness, PtyReader, Termios,
};
use ledger::ModeLedger;

use nix::pty::{openpty, Winsize};
use nix::sys::signal::{kill, Signal};
use nix::sys::wait::{waitpid, WaitPidFlag, WaitStatus};
use nix::unistd::Pid;

use eukhe_tui::agents_view::AgentsViewUiMode;
use eukhe_tui::config_selector::{
  run_config_selector, ConfigSelector, ConfigSelectorOptions, SelectorRow,
};
use eukhe_tui::interactive::{run_interactive, UiMode};

const KITTY_FLAGS_PUSH: &[u8] = b"\x1b[>7u";
const KITTY_QUERY: &[u8] = b"\x1b[?u";
const KITTY_ANSWER: &[u8] = b"\x1b[?7u\x1b[?62;c";
const EXIT_TAIL: &[u8] = b"\x1b[?2026l\x1b[0m";
const PASTE_OFF: &[u8] = b"\x1b[?2004l";
const PASTE_ON: &[u8] = b"\x1b[?2004h";

const CHILD_MODE_ENV: &str = "EUKHE_DIFF_CHILD_MODE";
const CHILD_SOCKET_ENV: &str = "EUKHE_DIFF_CHILD_SOCKET";
const CHILD_FIXTURE_ENV: &str = "EUKHE_DIFF_CHILD_FIXTURE";
const CHILD_REPLAY_FLAGS_ENV: &str = "EUKHE_DIFF_CHILD_REPLAY_FLAGS";
const CHILD_SELECTOR_FLAGS_ENV: &str = "EUKHE_DIFF_CHILD_SELECTOR_FLAGS";
const CHILD_TERM: &str = "xterm-256color";

#[test]
fn diff_chat_child_mode() {
  let Some(socket) = std::env::var(CHILD_SOCKET_ENV).ok() else {
    return;
  };
  enter_child_session();
  let options = child_options(PathBuf::from(socket));
  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let outcome = runtime
    .block_on(run_interactive(options.clone(), UiMode::Terminal))
    .expect("the chat surface ran");
  if outcome.return_to_agents_view {
    let anchor = (!outcome.session_id.is_empty()).then(|| outcome.session_id.clone());
    let view_options = view_options(options.socket_path, anchor);
    let view = runtime.block_on(eukhe_tui::agents_view::run_agents_view(
      view_options,
      AgentsViewUiMode::Terminal,
      None,
    ));
    if let Ok(view) = view {
      if let Some(link) = view.link {
        link.close();
      }
    }
  }
  quiet_child_epilogue();
}

#[test]
fn diff_view_child_mode() {
  let Some(socket) = std::env::var(CHILD_SOCKET_ENV).ok() else {
    return;
  };
  enter_child_session();
  let options = view_options(PathBuf::from(socket), None);
  let runtime = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .expect("tokio runtime");
  let view = runtime.block_on(eukhe_tui::agents_view::run_agents_view(
    options,
    AgentsViewUiMode::Terminal,
    None,
  ));
  if let Ok(view) = view {
    if let Some(link) = view.link {
      link.close();
    }
  }
  quiet_child_epilogue();
}

#[test]
fn diff_selector_child_mode() {
  if std::env::var(CHILD_MODE_ENV).ok().as_deref() != Some("selector") {
    return;
  }
  enter_child_session();
  let flags = std::env::var(CHILD_SELECTOR_FLAGS_ENV).unwrap_or_default();
  let fail_toggle = flags.split(',').any(|flag| flag == "fail-toggle");
  let remap_exit = flags.split(',').any(|flag| flag == "remap-exit");

  let rows = vec![
    SelectorRow::Group("Resources".to_string()),
    SelectorRow::Item {
      key: "0".to_string(),
      label: "kernel".to_string(),
      checked: true,
      type_label: "tool".to_string(),
      path: "eukhe-core/kernel".to_string(),
    },
  ];
  let selector = ConfigSelector::new(rows);
  let theme = eukhe_tui::theme::Theme::builtin("forge", eukhe_tui::theme::detect_color_mode());
  let keybindings = if remap_exit {
    let mut bindings = eukhe_tui::keybindings::KeybindingsConfig::new();
    bindings.insert("app.clear".to_string(), vec!["ctrl+q".to_string()]);
    eukhe_tui::keybindings::KeybindingsManager::with_user_bindings(&bindings)
  } else {
    eukhe_tui::keybindings::KeybindingsManager::new()
  };
  let options = ConfigSelectorOptions::new(
    theme,
    keybindings,
    eukhe_tui::screen_mode::ScreenMode::Inline,
  );
  let mut on_toggle = move |_key: &str, _enabled: bool| -> anyhow::Result<()> {
    if fail_toggle {
      anyhow::bail!("the toggle persistence failed (the error route)");
    }
    Ok(())
  };
  let _ = run_config_selector(selector, options, &mut on_toggle);
  quiet_child_epilogue();
}

#[test]
fn diff_replay_child_mode() {
  let Some(fixture) = std::env::var(CHILD_FIXTURE_ENV).ok() else {
    return;
  };
  enter_child_session();
  let flags = std::env::var(CHILD_REPLAY_FLAGS_ENV).unwrap_or_default();
  let panic_after_frame = flags.split(',').any(|flag| flag == "panic");
  let stream =
    eukhe_tui::session::JsonlSessionStream::from_path(Path::new(&fixture)).expect("fixture");
  let options = eukhe_tui::app::AppOptions {
    theme: eukhe_tui::theme::Theme::builtin("forge", eukhe_tui::theme::detect_color_mode()),
    panic_after_frame,
    ..Default::default()
  };
  let _ = eukhe_tui::app::run_app(Box::new(stream), &options, Box::new(|_text| {}));
  quiet_child_epilogue();
}

fn write_replay_fixture() -> String {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let path = dir.path().join("fixture.jsonl");
  let fixture = concat!(
    r#"{"type":"message","message":{"role":"user","content":[{"type":"text","text":"replay row 0"}],"timestamp":1}}"#,
    "\n",
    r#"{"type":"message","message":{"role":"assistant","content":[{"type":"text","text":"replay row 1 https://example.com/replay"}],"api":"faux:1","provider":"faux","model":"faux-1","usage":{"input":1,"output":1,"cacheRead":0,"cacheWrite":0,"totalTokens":2,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}},"stopReason":"stop","timestamp":2}}"#,
    "\n",
  );
  std::fs::write(&path, fixture).expect("write fixture");
  std::mem::forget(dir);
  path.display().to_string()
}

#[test]
fn parity_exit_through_slash_command_restores_every_mode() {
  let _lock = harness_lock();
  let mut harness = DifferentialHarness::start(&ChildSpec::new("chat"));
  harness.answer_kitty_query();
  harness.wait_from_start(b"row 0", "the attach snapshot rendered");

  let mark = harness.mark();
  harness.write(b"/exit\r");
  harness.wait_from(mark, EXIT_TAIL, "the parity exit wrote the restore tail");
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(
    exit,
    Some(0),
    "the child exited cleanly through the parity exit"
  );

  harness.assert_terminal_state_restored("the parity exit (/exit)");
}

#[test]
fn parity_exit_through_the_ctrl_c_pair_restores_every_mode() {
  let _lock = harness_lock();
  let mut harness = DifferentialHarness::start(&ChildSpec::new("chat"));
  harness.answer_kitty_query();
  harness.wait_from_start(b"row 0", "the attach snapshot rendered");

  let mark = harness.mark();
  harness.write(b"\x03");
  harness.drain_until_quiet(4);
  harness.write(b"\x03");
  harness.wait_from(mark, EXIT_TAIL, "the ctrl+c pair exited the surface");
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(
    exit,
    Some(0),
    "the child exited cleanly through the ctrl+c pair"
  );

  harness.assert_terminal_state_restored("the parity exit (the ctrl+c pair)");
}

#[test]
fn the_detach_handoff_then_the_view_exit_restores_every_mode() {
  let _lock = harness_lock();
  let mut harness = DifferentialHarness::start(&ChildSpec::new("chat"));
  harness.answer_kitty_query();
  harness.wait_from_start(b"row 0", "the attach snapshot rendered");

  let mark = harness.mark();
  harness.write(b"\x1b[D");
  harness.wait_from(
    mark,
    b"Search sessions",
    "the agents view mounts behind the handoff",
  );
  harness.write(b"\x1b[27u");
  harness.wait_from(mark, EXIT_TAIL, "the view's exit released the terminal");
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(
    exit,
    Some(0),
    "the child exited cleanly through the view exit"
  );

  harness.assert_terminal_state_restored("the detach handoff (chat -> view -> exit)");
}

#[test]
fn the_force_quit_watchdog_restores_every_mode() {
  let _lock = harness_lock();
  let mut harness = DifferentialHarness::start(&ChildSpec::new("chat").stall(&["list"]));
  harness.answer_kitty_query();
  harness.wait_from_start(b"row 0", "the attach snapshot rendered");

  harness.write(b"/list\r");
  harness.drain_until_quiet(4);
  harness.write(b"\x03");
  harness.write(b"\x03");
  harness.wait_from_start(EXIT_TAIL, "the force-quit restore wrote the restore tail");
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(
    exit,
    Some(0),
    "the watchdog force-quit exited the process cleanly"
  );

  harness.assert_terminal_state_restored("the force-quit watchdog");
}

#[test]
fn the_agents_view_fresh_exit_restores_every_mode() {
  let _lock = harness_lock();
  let mut harness = DifferentialHarness::start(&ChildSpec::new("view"));
  harness.answer_kitty_query();
  harness.wait_from_start(b"Search sessions", "the agents view mounts");

  let mark = harness.mark();
  harness.write(b"\x1b[27u");
  harness.wait_from(mark, EXIT_TAIL, "the view's exit released the terminal");
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(
    exit,
    Some(0),
    "the child exited cleanly through the view exit"
  );

  harness.assert_terminal_state_restored("the agents view's fresh exit");
}

#[test]
fn the_agents_view_roster_failure_behind_a_handoff_restores_every_mode() {
  let _lock = harness_lock();
  let mut harness = DifferentialHarness::start(&ChildSpec::new("chat"));
  harness.answer_kitty_query();
  harness.wait_from_start(b"row 0", "the attach snapshot rendered");

  harness.refuse_later_connections();

  let mark = harness.mark();
  harness.write(b"\x1b[D");
  harness.wait_from(mark, EXIT_TAIL, "the failed handoff released the terminal");
  let exit = harness.wait_child_exit(Duration::from_secs(30));
  assert_eq!(exit, Some(0), "the child exited after the roster failure");

  harness.assert_terminal_state_restored("the agents view's roster failure behind a handoff");
}

#[test]
fn the_config_selector_esc_close_restores_every_mode() {
  let _lock = harness_lock();
  let mut harness = DifferentialHarness::start(&ChildSpec::new("selector"));
  harness.answer_kitty_query();
  harness.wait_from_start(b"Resource Configuration", "the selector mounts");

  let mark = harness.mark();
  harness.write(b"\x1b");
  harness.wait_from(
    mark,
    EXIT_TAIL,
    "the selector's close wrote the restore tail",
  );
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(exit, Some(0), "the child exited cleanly through the close");

  harness.assert_terminal_state_restored("the config selector's Esc close");
}

#[test]
fn the_config_selector_remapped_exit_action_restores_every_mode() {
  let _lock = harness_lock();
  let mut harness = DifferentialHarness::start(
    &ChildSpec::new("selector").env(CHILD_SELECTOR_FLAGS_ENV, "remap-exit"),
  );
  harness.answer_kitty_query();
  harness.wait_from_start(b"Resource Configuration", "the selector mounts");

  let mark = harness.mark();
  harness.write(b"\x11");
  harness.wait_from(
    mark,
    EXIT_TAIL,
    "the selector's exit wrote the restore tail",
  );
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(
    exit,
    Some(0),
    "the child exited cleanly through the exit action"
  );

  harness.assert_terminal_state_restored("the config selector's remapped exit action");
}

#[test]
fn the_config_selector_toggle_error_restores_every_mode() {
  let _lock = harness_lock();
  let mut harness = DifferentialHarness::start(
    &ChildSpec::new("selector").env(CHILD_SELECTOR_FLAGS_ENV, "fail-toggle"),
  );
  harness.answer_kitty_query();
  harness.wait_from_start(b"Resource Configuration", "the selector mounts");

  let mark = harness.mark();
  harness.write(b" ");
  harness.wait_from(mark, EXIT_TAIL, "the error return wrote the restore tail");
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(exit, Some(0), "the child exited after the toggle error");

  harness.assert_terminal_state_restored("the config selector's toggle error");
}

#[test]
fn the_replay_surface_clean_exit_restores_every_mode() {
  let _lock = harness_lock();
  let fixture = write_replay_fixture();
  let mut harness =
    DifferentialHarness::start(&ChildSpec::new("replay").env(CHILD_FIXTURE_ENV, fixture));
  harness.answer_kitty_query();
  harness.wait_from_start(b"replay row 0", "the replay surface mounted");

  let mark = harness.mark();
  harness.write(b"\x03");
  harness.wait_from(mark, EXIT_TAIL, "the replay exit wrote the restore tail");
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(exit, Some(0), "the replay child exited cleanly");

  harness.assert_terminal_state_restored("the replay surface's clean exit");
}

#[test]
fn the_panic_unwind_restores_every_mode() {
  let _lock = harness_lock();
  let fixture = write_replay_fixture();
  let mut harness = DifferentialHarness::start(
    &ChildSpec::new("replay")
      .env(CHILD_FIXTURE_ENV, fixture)
      .env(CHILD_REPLAY_FLAGS_ENV, "panic"),
  );
  harness.wait_from_start(b"replay row 0", "the replay surface mounted");

  harness.wait_from_start(
    EXIT_TAIL,
    "the unwind guard's restore wrote the restore tail",
  );
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(
    exit,
    Some(101),
    "the panic child died with the unwind's exit code (got {exit:?})"
  );

  harness.assert_terminal_state_restored("the panic unwind");
}

#[test]
fn the_pre_mount_daemon_refusal_arms_nothing() {
  let _lock = harness_lock();
  let dir = tempfile::TempDir::new().expect("temp dir");
  let socket = dir.path().join("dead.sock");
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
  let before = Termios::capture(&pty.master);
  let mut child = spawn_child(&ChildSpec::new("chat"), &socket, &pty.slave);
  let mut reader = PtyReader::new(pty.master);
  let deadline = Instant::now() + Duration::from_secs(30);
  loop {
    let mut buffer = [0u8; 8192];
    match reader.file.read(&mut buffer) {
      Ok(0) | Err(_) => {}
      Ok(n) => reader.output.extend_from_slice(&buffer[..n]),
    }
    if child.try_wait().ok().flatten().is_some() || Instant::now() > deadline {
      break;
    }
    std::thread::sleep(Duration::from_millis(25));
  }
  let status = child.try_wait().ok().flatten();
  assert!(
    status.is_some(),
    "the refused child exited within the budget"
  );

  let mut ledger = ModeLedger::default();
  ledger.scan(&reader.output);
  assert!(
    ledger.dec_modes.is_empty() && ledger.kitty_pushes == 0 && ledger.kitty_sets.is_empty(),
    "the pre-mount failure wrote terminal modes it never owned"
  );
  ledger.assert_delta_empty("the pre-mount daemon refusal");
  let after = Termios::capture(&reader.file);
  assert!(
    before.delta_is_empty(&after),
    "the pre-mount failure changed the pty's termios: {} -> {}",
    before.describe(),
    after.describe()
  );
  let _ = child.kill();
  let _ = child.wait();
}

fn sigtstp_session_runner() -> bool {
  nix::unistd::tcgetpgrp(std::io::stdin()).is_ok()
}

fn sigtstp_stops_processes() -> bool {
  let mut child = Command::new("sh")
    .arg("-c")
    .arg("kill -TSTP 0; sleep 5")
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .process_group(0)
    .spawn()
    .expect("the stop-capability probe spawns");
  let deadline = Instant::now() + Duration::from_millis(1_500);
  let stops = loop {
    match waitpid(
      Pid::from_raw(child.id() as i32),
      Some(WaitPidFlag::WNOHANG | WaitPidFlag::WUNTRACED),
    ) {
      Ok(WaitStatus::Stopped(..)) => break true,
      Ok(WaitStatus::Exited(..) | WaitStatus::Signaled(..)) => break false,
      _ if Instant::now() > deadline => break false,
      _ => std::thread::sleep(Duration::from_millis(25)),
    }
  };
  let _ = child.kill();
  let _ = child.wait();
  if !stops {
    eprintln!(
      "skipping the suspend differential: this environment's SIGTSTP \
             does not stop a process (the fleet's suspend e2e gate holds the \
             same contract)"
    );
  }
  stops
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

#[test]
fn the_suspend_cycle_hands_a_whole_terminal_to_the_shell_and_back() {
  if !sigtstp_session_runner() || !sigtstp_stops_processes() {
    return;
  }
  match nix::unistd::setsid() {
    Ok(_) => {}
    Err(error) => panic!("the harness could not start a fresh session: {error}"),
  }
  let _lock = harness_lock();
  let mut harness =
    DifferentialHarness::start(&ChildSpec::new("chat").session(ChildSession::RunnerGroup));
  harness.answer_kitty_query();
  harness.wait_from_start(b"row 0", "the attach snapshot rendered");
  let child_id = harness.child.id();

  let mark = harness.mark();
  harness.write(b"\x1a");
  harness.wait_from(mark, PASTE_OFF, "the suspend released bracketed paste");
  wait_for_stopped(child_id, "the suspend cycle stopped the group");

  harness.drain_until_quiet(4);
  let stopped = harness.output();
  let mut ledger = ModeLedger::default();
  ledger.scan(&stopped);
  ledger.assert_delta_empty("the suspend cycle's stop point");
  let at_stop = Termios::capture(&harness.master.file);
  assert!(
    harness.before.delta_is_empty(&at_stop),
    "the suspend left the pty's termios changed: {} -> {}",
    harness.before.describe(),
    at_stop.describe()
  );

  kill(Pid::from_raw(child_id as i32), Signal::SIGCONT).expect("SIGCONT");
  let resume_mark = harness.mark();
  harness.wait_from(resume_mark, PASTE_ON, "the resume re-armed bracketed paste");
  harness.drain_until_quiet(6);
  let mark = harness.mark();
  harness.write(b"/exit\r");
  harness.wait_from(
    mark,
    EXIT_TAIL,
    "the resumed session exited through the parity exit",
  );
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(
    exit,
    Some(0),
    "the child exited cleanly after the suspend cycle"
  );

  harness.assert_terminal_state_restored("the suspend cycle's final exit");
}

#[test]
fn the_late_kitty_answer_inside_the_exit_window_is_stood_down() {
  let _lock = harness_lock();
  let mut harness = DifferentialHarness::start(&ChildSpec::new("chat"));
  harness.wait_from_start(KITTY_QUERY, "the kitty capability query");
  harness.wait_from_start(b"row 0", "the attach snapshot rendered");

  let mark = harness.mark();
  harness.write(b"/exit\r");
  harness.wait_from(mark, b"\x1b[>4;0m", "the exit's first teardown byte");
  harness.try_write(KITTY_ANSWER);
  harness.wait_from(mark, EXIT_TAIL, "the parity exit wrote the restore tail");
  let exit = harness.wait_child_exit(Duration::from_secs(20));
  assert_eq!(
    exit,
    Some(0),
    "the child exited cleanly through the parity exit"
  );

  let stream = harness.output();
  assert!(
    find_subsequence(&stream, KITTY_FLAGS_PUSH).is_none(),
    "the late answer pushed the kitty flags after the exit standdown"
  );
  harness.assert_terminal_state_restored("the late kitty answer inside the exit window");
}
