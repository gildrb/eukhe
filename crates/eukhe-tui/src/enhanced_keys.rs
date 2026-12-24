use anyhow::Result;
use std::io::{IsTerminal, Stdout, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

const ENABLE_BRACKETED_PASTE: &[u8] = b"\x1b[?2004h";
const DISABLE_BRACKETED_PASTE: &[u8] = b"\x1b[?2004l";
const ENABLE_KITTY_FLAGS: &[u8] = b"\x1b[>7u";
const POP_KITTY_FLAGS: &[u8] = b"\x1b[<u";
const STALE_LEVEL_DRAIN: usize = 3;
const MODIFY_OTHER_KEYS_RESET: &[u8] = b"\x1b[>4;0m";
const KITTY_QUERY_FALLBACK: Duration = Duration::from_millis(150);

static BRACKETED_PASTE_ACTIVE: AtomicBool = AtomicBool::new(false);
static KITTY_ACTIVE: AtomicBool = AtomicBool::new(false);
static QUERY_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static KITTY_SUPPORTED: AtomicBool = AtomicBool::new(false);
static KITTY_PROBED: AtomicBool = AtomicBool::new(false);
static MODE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static EXIT_RELEASE: AtomicBool = AtomicBool::new(false);

fn lock_modes() -> std::sync::MutexGuard<'static, ()> {
  MODE_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn query_in_flight() -> bool {
  QUERY_IN_FLIGHT.load(Ordering::SeqCst)
}

pub(crate) fn release_for_exit() {
  EXIT_RELEASE.store(true, Ordering::SeqCst);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KittyAction {
  Probe,
  PushFlags,
  None,
}

fn kitty_action(
  kitty_supported: bool,
  kitty_probed: bool,
  kitty_active: bool,
  query_in_flight: bool,
) -> KittyAction {
  if kitty_active || query_in_flight {
    return KittyAction::None;
  }
  if kitty_supported {
    return KittyAction::PushFlags;
  }
  if kitty_probed {
    return KittyAction::None;
  }
  KittyAction::Probe
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyboardCapability {
  Supported,
  Unsupported,
  Unknown,
}

#[derive(Default)]
struct TerminalEnvironment<'a> {
  term: Option<&'a str>,
  term_program: Option<&'a str>,
  kitty_window_id: Option<&'a str>,
  ghostty_resources_dir: Option<&'a str>,
  wezterm_pane: Option<&'a str>,
  tmux: Option<&'a str>,
  sty: Option<&'a str>,
  zellij: Option<&'a str>,
  ssh_connection: Option<&'a str>,
  ssh_tty: Option<&'a str>,
}

fn keyboard_capability(env: &TerminalEnvironment<'_>) -> KeyboardCapability {
  let term = env.term.unwrap_or_default();
  if env.tmux.is_some()
    || env.sty.is_some()
    || env.zellij.is_some()
    || env.ssh_connection.is_some()
    || env.ssh_tty.is_some()
    || term.starts_with("tmux")
    || term.starts_with("screen")
  {
    return KeyboardCapability::Unknown;
  }
  if matches!(term, "dumb" | "linux") {
    return KeyboardCapability::Unsupported;
  }
  if env.kitty_window_id.is_some()
    || env.ghostty_resources_dir.is_some()
    || env.wezterm_pane.is_some()
    || matches!(env.term_program, Some("kitty" | "ghostty" | "WezTerm"))
  {
    return KeyboardCapability::Supported;
  }
  KeyboardCapability::Unknown
}

fn local_keyboard_capability() -> KeyboardCapability {
  let term = std::env::var("TERM").ok();
  let term_program = std::env::var("TERM_PROGRAM").ok();
  let kitty_window_id = std::env::var("KITTY_WINDOW_ID").ok();
  let ghostty_resources_dir = std::env::var("GHOSTTY_RESOURCES_DIR").ok();
  let wezterm_pane = std::env::var("WEZTERM_PANE").ok();
  let tmux = std::env::var("TMUX").ok();
  let sty = std::env::var("STY").ok();
  let zellij = std::env::var("ZELLIJ").ok();
  let ssh_connection = std::env::var("SSH_CONNECTION").ok();
  let ssh_tty = std::env::var("SSH_TTY").ok();
  keyboard_capability(&TerminalEnvironment {
    term: term.as_deref(),
    term_program: term_program.as_deref(),
    kitty_window_id: kitty_window_id.as_deref(),
    ghostty_resources_dir: ghostty_resources_dir.as_deref(),
    wezterm_pane: wezterm_pane.as_deref(),
    tmux: tmux.as_deref(),
    sty: sty.as_deref(),
    zellij: zellij.as_deref(),
    ssh_connection: ssh_connection.as_deref(),
    ssh_tty: ssh_tty.as_deref(),
  })
}

fn record_kitty_supported() {
  KITTY_SUPPORTED.store(true, Ordering::SeqCst);
}

pub(crate) fn enable(out: &mut Stdout) -> Result<()> {
  if !out.is_terminal() {
    return Ok(());
  }
  let _modes = lock_modes();
  EXIT_RELEASE.store(false, Ordering::SeqCst);
  if !BRACKETED_PASTE_ACTIVE.swap(true, Ordering::SeqCst) {
    write_all(out, ENABLE_BRACKETED_PASTE)?;
  }
  write_all(out, MODIFY_OTHER_KEYS_RESET)?;
  match kitty_action(
    KITTY_SUPPORTED.load(Ordering::SeqCst),
    KITTY_PROBED.load(Ordering::SeqCst),
    KITTY_ACTIVE.load(Ordering::SeqCst),
    QUERY_IN_FLIGHT.load(Ordering::SeqCst),
  ) {
    KittyAction::Probe => match local_keyboard_capability() {
      KeyboardCapability::Supported => {
        KITTY_PROBED.store(true, Ordering::SeqCst);
        record_kitty_supported();
        push_kitty_flags(out)?;
      }
      KeyboardCapability::Unsupported => {
        KITTY_PROBED.store(true, Ordering::SeqCst);
      }
      KeyboardCapability::Unknown => {
        if !QUERY_IN_FLIGHT.swap(true, Ordering::SeqCst) {
          KITTY_PROBED.store(true, Ordering::SeqCst);
          spawn_kitty_probe();
        }
      }
    },
    KittyAction::PushFlags => push_kitty_flags(out)?,
    KittyAction::None => {}
  }
  Ok(())
}

fn push_kitty_flags(out: &mut Stdout) -> Result<()> {
  if !KITTY_ACTIVE.swap(true, Ordering::SeqCst) {
    for _ in 0..STALE_LEVEL_DRAIN {
      write_all(out, POP_KITTY_FLAGS)?;
    }
    write_all(out, ENABLE_KITTY_FLAGS)?;
  }
  Ok(())
}

pub(crate) fn disable(out: &mut Stdout) -> Result<()> {
  if !out.is_terminal() {
    return Ok(());
  }
  let _modes = lock_modes();
  if BRACKETED_PASTE_ACTIVE.swap(false, Ordering::SeqCst) {
    write_all(out, DISABLE_BRACKETED_PASTE)?;
  }
  if KITTY_ACTIVE.swap(false, Ordering::SeqCst) {
    write_all(out, POP_KITTY_FLAGS)?;
  }
  write_all(out, MODIFY_OTHER_KEYS_RESET)?;
  Ok(())
}

pub(crate) fn drain(out: &mut Stdout) {
  drain_bounded(out, DRAIN_MAX);
}

pub(crate) fn drain_for_exit(out: &mut Stdout) {
  drain_bounded(out, EXIT_DRAIN_MAX);
}

pub(crate) fn drain_for_handoff(out: &mut Stdout) {
  disable_keyboard_modes(out);
  if !enhanced_keys_active() {
    return;
  }
  let start = std::time::Instant::now();
  let mut observed_input = false;
  while start.elapsed() < DRAIN_MAX {
    match crossterm::event::poll(Duration::ZERO) {
      Ok(true) => {
        let _ = crossterm::event::read();
        observed_input = true;
      }
      Ok(false) | Err(_) => break,
    }
  }
  if observed_input {
    drain_until_idle(DRAIN_MAX.saturating_sub(start.elapsed()));
  }
}

fn drain_bounded(out: &mut Stdout, max: Duration) {
  disable_keyboard_modes(out);
  if !enhanced_keys_active() {
    return;
  }
  drain_until_idle(max);
}

fn drain_until_idle(max: Duration) {
  let start = std::time::Instant::now();
  let mut last_input = start;
  while start.elapsed() < max && last_input.elapsed() < DRAIN_IDLE {
    match crossterm::event::poll(DRAIN_IDLE.min(max.saturating_sub(start.elapsed()))) {
      Ok(true) => {
        let _ = crossterm::event::read();
        last_input = std::time::Instant::now();
      }
      Ok(false) | Err(_) => break,
    }
  }
}

const DRAIN_MAX: Duration = Duration::from_secs(1);
const DRAIN_IDLE: Duration = Duration::from_millis(50);
const EXIT_DRAIN_MAX: Duration = Duration::from_millis(400);

pub(crate) fn kitty_active() -> bool {
  KITTY_ACTIVE.load(Ordering::SeqCst)
}

#[cfg(test)]
pub(crate) fn set_kitty_active_for_tests(active: bool) {
  KITTY_ACTIVE.store(active, Ordering::SeqCst);
}

#[cfg(test)]
pub(crate) static TEST_STATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn enhanced_keys_active() -> bool {
  BRACKETED_PASTE_ACTIVE.load(Ordering::SeqCst) || KITTY_ACTIVE.load(Ordering::SeqCst)
}

fn disable_keyboard_modes(out: &mut Stdout) {
  let _modes = lock_modes();
  if KITTY_ACTIVE.swap(false, Ordering::SeqCst) {
    let _ = write_all(out, POP_KITTY_FLAGS);
  }
  let _ = write_all(out, MODIFY_OTHER_KEYS_RESET);
}

fn write_all(out: &mut Stdout, sequence: &[u8]) -> Result<()> {
  out.write_all(sequence)?;
  out.flush()?;
  Ok(())
}

fn enable_kitty(out: &mut Stdout) {
  record_kitty_supported();
  let _modes = lock_modes();
  if EXIT_RELEASE.load(Ordering::SeqCst) {
    return;
  }
  if !KITTY_ACTIVE.swap(true, Ordering::SeqCst) {
    for _ in 0..STALE_LEVEL_DRAIN {
      let _ = write_all(out, POP_KITTY_FLAGS);
    }
    let _ = write_all(out, ENABLE_KITTY_FLAGS);
  }
}

pub(crate) fn pop_stale_levels(out: &mut Stdout) {
  if !out.is_terminal() {
    return;
  }
  let _modes = lock_modes();
  for _ in 0..STALE_LEVEL_DRAIN {
    let _ = write_all(out, POP_KITTY_FLAGS);
  }
}

fn spawn_kitty_probe() {
  let probe = std::thread::Builder::new()
    .name("tui-kitty-probe".to_string())
    .spawn(|| {
      let (answer_tx, answer_rx) = mpsc::channel();
      let reader = std::thread::Builder::new()
        .name("tui-kitty-probe-read".to_string())
        .spawn(move || {
          let modes = lock_modes();
          let raw_bracket_on = crossterm::terminal::is_raw_mode_enabled().unwrap_or(false);
          if EXIT_RELEASE.load(Ordering::SeqCst) || !raw_bracket_on {
            let _ = answer_tx.send(Ok(false));
            return;
          }
          let _ = answer_tx.send(crossterm::terminal::supports_keyboard_enhancement_checked_raw());
          drop(modes);
        });
      match answer_rx.recv_timeout(KITTY_QUERY_FALLBACK) {
        Ok(Ok(true)) => {
          enable_kitty(&mut std::io::stdout());
          QUERY_IN_FLIGHT.store(false, Ordering::SeqCst);
        }
        Ok(_) => {
          QUERY_IN_FLIGHT.store(false, Ordering::SeqCst);
        }
        Err(_) => {
          std::thread::Builder::new()
            .name("tui-kitty-probe-late".to_string())
            .spawn(move || {
              let answer = answer_rx
                .recv()
                .unwrap_or_else(|_| Err(std::io::Error::other("the kitty probe reader exited")));
              if let Ok(true) = answer {
                record_kitty_supported();
                if BRACKETED_PASTE_ACTIVE.load(Ordering::SeqCst) {
                  enable_kitty(&mut std::io::stdout());
                }
              }
              QUERY_IN_FLIGHT.store(false, Ordering::SeqCst);
            })
            .ok();
        }
      }
      if let Ok(handle) = reader {
        let _ = handle.join();
      }
    });
  if probe.is_err() {
    QUERY_IN_FLIGHT.store(false, Ordering::SeqCst);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn lock_state() -> std::sync::MutexGuard<'static, ()> {
    TEST_STATE_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
  }

  fn reset_state() {
    BRACKETED_PASTE_ACTIVE.store(false, Ordering::SeqCst);
    KITTY_ACTIVE.store(false, Ordering::SeqCst);
    QUERY_IN_FLIGHT.store(false, Ordering::SeqCst);
    KITTY_SUPPORTED.store(false, Ordering::SeqCst);
    KITTY_PROBED.store(false, Ordering::SeqCst);
    EXIT_RELEASE.store(false, Ordering::SeqCst);
  }

  #[test]
  fn the_query_runs_once_and_a_settled_no_never_re_queries() {
    let _lock = lock_state();
    reset_state();
    assert_eq!(kitty_action(false, false, false, false), KittyAction::Probe);
    assert_eq!(kitty_action(false, true, false, true), KittyAction::None);
    assert_eq!(kitty_action(false, true, false, false), KittyAction::None);
  }

  #[test]
  fn only_direct_terminal_markers_skip_the_probe() {
    for env in [
      TerminalEnvironment {
        kitty_window_id: Some("42"),
        ..Default::default()
      },
      TerminalEnvironment {
        ghostty_resources_dir: Some("/ghostty"),
        ..Default::default()
      },
      TerminalEnvironment {
        wezterm_pane: Some("3"),
        ..Default::default()
      },
      TerminalEnvironment {
        term_program: Some("ghostty"),
        ..Default::default()
      },
    ] {
      assert_eq!(keyboard_capability(&env), KeyboardCapability::Supported);
    }
    for env in [
      TerminalEnvironment {
        term: Some("dumb"),
        ..Default::default()
      },
      TerminalEnvironment {
        term: Some("linux"),
        ..Default::default()
      },
    ] {
      assert_eq!(keyboard_capability(&env), KeyboardCapability::Unsupported);
    }
    for env in [
      TerminalEnvironment::default(),
      TerminalEnvironment {
        term: Some("xterm-ghostty"),
        ..Default::default()
      },
      TerminalEnvironment {
        term_program: Some("vscode"),
        ..Default::default()
      },
      TerminalEnvironment {
        term: Some("tmux-256color"),
        ghostty_resources_dir: Some("/ghostty"),
        ..Default::default()
      },
      TerminalEnvironment {
        tmux: Some("/tmp/tmux"),
        kitty_window_id: Some("42"),
        ..Default::default()
      },
      TerminalEnvironment {
        ssh_connection: Some("remote"),
        wezterm_pane: Some("3"),
        ..Default::default()
      },
      TerminalEnvironment {
        zellij: Some("0"),
        ghostty_resources_dir: Some("/ghostty"),
        ..Default::default()
      },
    ] {
      assert_eq!(keyboard_capability(&env), KeyboardCapability::Unknown);
    }
  }

  #[test]
  fn a_resume_re_applies_the_flags_from_the_recorded_capability() {
    let _lock = lock_state();
    reset_state();
    record_kitty_supported();
    assert_eq!(kitty_action(true, true, true, false), KittyAction::None);
    assert_eq!(
      kitty_action(true, true, false, false),
      KittyAction::PushFlags
    );
  }

  #[test]
  fn a_suspend_resume_cycle_after_a_settled_no_probe_does_not_probe() {
    let _lock = lock_state();
    reset_state();
    KITTY_PROBED.store(true, Ordering::SeqCst);
    assert_eq!(kitty_action(false, true, false, false), KittyAction::None);
    assert_eq!(kitty_action(false, true, false, true), KittyAction::None);
  }

  #[test]
  fn enable_disable_roundtrip_on_pipes_touches_no_state() {
    let _lock = lock_state();
    reset_state();
    let mut out = std::io::stdout();
    let plain = out.is_terminal();
    enable(&mut out).expect("enable");
    if !plain {
      assert!(!enhanced_keys_active());
    }
    disable(&mut out).expect("disable");
    assert!(!enhanced_keys_active());
  }

  #[test]
  fn release_for_exit_stands_a_late_probe_answer_down() {
    let _lock = lock_state();
    reset_state();
    release_for_exit();
    enable_kitty(&mut std::io::stdout());
    assert!(!KITTY_ACTIVE.load(Ordering::SeqCst));
  }
}
