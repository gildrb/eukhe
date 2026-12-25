use super::*;

/// The state flags are process-global, so every test serializes
/// through one lock.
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

/// The first terminal mount queries kitty; a settled-no answer never
/// re-queries on a later start. This locks the once-per-process
/// contract: pre-fix, every start (including every SIGCONT resume)
/// re-armed the probe, whose 2s crossterm support check starved the
/// app reader for its whole budget on terminals that never answer
/// the query.
#[test]
fn the_query_runs_once_and_a_settled_no_never_re_queries() {
  let _lock = lock_state();
  reset_state();
  // First mount: probe.
  assert_eq!(kitty_action(false, false, false, false), KittyAction::Probe);
  // In flight: nothing (the late answer upgrades on its own).
  assert_eq!(kitty_action(false, true, false, true), KittyAction::None);
  // Settled no-kitty: nothing, forever -- the second start and every
  // later resume must not run the query again.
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

/// A suspend/resume cycle on a kitty-capable terminal re-applies the
/// flags from the recorded capability instead of re-querying: the
/// disable popped them, the resume pushes them back.
#[test]
fn a_resume_re_applies_the_flags_from_the_recorded_capability() {
  let _lock = lock_state();
  reset_state();
  record_kitty_supported();
  // The probe's answer arm through enable_kitty (the flags push):
  // active now, so a second enable without a disable does nothing.
  assert_eq!(kitty_action(true, true, true, false), KittyAction::None);
  // The suspend pops the flags; the resume pushes them back.
  assert_eq!(
    kitty_action(true, true, false, false),
    KittyAction::PushFlags
  );
}

/// The flag-level suspend/resume cycle with a settled-no probe: the
/// resume's enable must not probe again -- the exact transition the
/// e2e's no-query-after-SIGCONT assertion locks from the outside.
#[test]
fn a_suspend_resume_cycle_after_a_settled_no_probe_does_not_probe() {
  let _lock = lock_state();
  reset_state();
  // First mount probed and settled no.
  KITTY_PROBED.store(true, Ordering::SeqCst);
  // The suspend cycle: disable pops (nothing active), resume must
  // stay on the settled answer.
  assert_eq!(kitty_action(false, true, false, false), KittyAction::None);
  assert_eq!(kitty_action(false, true, false, true), KittyAction::None);
}

#[test]
fn enable_disable_roundtrip_on_pipes_touches_no_state() {
  let _lock = lock_state();
  reset_state();
  // stdout under `cargo test` is not a terminal: the harness keeps
  // plain pipes, so enable/disable record no state and probe nothing.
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
