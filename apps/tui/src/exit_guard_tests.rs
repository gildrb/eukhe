use super::*;
use crossterm::event::{KeyCode, KeyEventKind, KeyModifiers};

/// Serializes the tests that touch the process-global progress stamp:
/// the stamp is shared by every test thread, so a reader must hold
/// this lock across its whole observation window.
static PROGRESS_STATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn ctrl_c() -> KeyEvent {
  KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
}

#[test]
fn force_quit_holds_only_while_progress_is_fresh() {
  let now = Instant::now();
  let deadline = now + Duration::from_secs(1);
  // Before the deadline the watchdog never fires, progress or not.
  assert!(!force_quit_due(now, deadline, None));
  assert!(!force_quit_due(now, deadline, Some(now)));
  // Past the deadline with no progress ever observed: the wedged
  // shutdown -- fires at the deadline, unchanged.
  assert!(force_quit_due(deadline, deadline, None));
  // Past the deadline with progress inside the grace window: the
  // exit is draining a slow terminal -- hold.
  let fresh = deadline
    .checked_sub(Duration::from_millis(EXIT_PROGRESS_GRACE_MS))
    .expect("the grace window precedes the deadline");
  assert!(!force_quit_due(deadline, deadline, Some(fresh)));
  // Progress one millisecond older than the grace window: nothing
  // has moved for the whole window -- stalled, fire.
  let stale = deadline
    .checked_sub(Duration::from_millis(EXIT_PROGRESS_GRACE_MS + 1))
    .expect("the stale timestamp precedes the deadline");
  assert!(force_quit_due(deadline, deadline, Some(stale)));
}

#[test]
fn note_exit_progress_stamps_the_last_observation() {
  let _state = PROGRESS_STATE_LOCK.lock();
  {
    let mut last = LAST_EXIT_PROGRESS.lock().expect("progress lock");
    *last = None;
  }
  note_exit_progress();
  let first = LAST_EXIT_PROGRESS
    .lock()
    .expect("progress lock")
    .expect("the note stamped an observation");
  note_exit_progress();
  let second = LAST_EXIT_PROGRESS
    .lock()
    .expect("progress lock")
    .expect("the note stamped again");
  assert!(second >= first, "the stamp keeps the LAST observation");
}

#[test]
fn first_press_records_and_pairs_arm() {
  // A lone press (no previous) records only.
  assert_eq!(classify_pair(0, 500), CtrlCDecision::Record);
  // A second press inside the window arms the force quit.
  assert_eq!(classify_pair(500, 2_200), CtrlCDecision::ArmForceQuit);
  assert_eq!(
    classify_pair(500, 500 + CTRL_C_WINDOW_MS),
    CtrlCDecision::ArmForceQuit
  );
  // One outside the window records instead.
  assert_eq!(
    classify_pair(500, 501 + CTRL_C_WINDOW_MS),
    CtrlCDecision::Record
  );
}

#[test]
fn non_ctrl_c_keys_never_count() {
  let guard = ExitGuard::new();
  let plain_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE);
  guard.observe_key(&plain_c);
  assert_eq!(guard.state.last_ctrl_c_ms.load(Ordering::SeqCst), 0);
  let mut release = ctrl_c();
  release.kind = KeyEventKind::Release;
  guard.observe_key(&release);
  assert_eq!(guard.state.last_ctrl_c_ms.load(Ordering::SeqCst), 0);
  assert_eq!(guard.state.observed_ctrl_c.load(Ordering::SeqCst), 0);
}

/// The kitty copy chord (`ctrl+shift+c`) and `super+c` are not Ctrl+C:
/// the copy, then a plain Ctrl+C the loop handles (clearing the
/// prompt), leaves the force quit unarmed -- the scenario that killed
/// the healthy TUI with "shutdown stalled; forced exit".
#[test]
fn the_copy_chords_are_never_half_of_an_exit_pair() {
  let guard = ExitGuard::new();
  for chord in [
    KeyEvent::new(
      KeyCode::Char('c'),
      KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    ),
    KeyEvent::new(
      KeyCode::Char('C'),
      KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    ),
    KeyEvent::new(KeyCode::Char('c'), KeyModifiers::SUPER),
    KeyEvent::new(
      KeyCode::Char('c'),
      KeyModifiers::CONTROL | KeyModifiers::ALT,
    ),
  ] {
    guard.observe_key(&chord);
  }
  assert_eq!(guard.state.observed_ctrl_c.load(Ordering::SeqCst), 0);
  guard.observe_key(&ctrl_c());
  guard.note_ctrl_c_handled();
  assert_eq!(
    guard.state.force_deadline_ms.load(Ordering::SeqCst),
    u64::MAX,
    "a single handled Ctrl+C after the copy never arms the force quit"
  );
  guard.cancel();
}

#[test]
fn single_press_never_arms_and_pairs_arm_at_the_second_press() {
  let guard = ExitGuard::new();
  guard.observe_key(&ctrl_c());
  let first = guard.state.last_ctrl_c_ms.load(Ordering::SeqCst);
  assert!(first > 0);
  assert_eq!(
    guard.state.force_deadline_ms.load(Ordering::SeqCst),
    u64::MAX,
    "a single press never arms the force quit"
  );
  guard.observe_key(&ctrl_c());
  let second = guard.state.last_ctrl_c_ms.load(Ordering::SeqCst);
  // Two presses can land in the same millisecond; both must read as
  // recorded (never 0), and the second at least the first.
  assert!(second >= first);
  let deadline = guard.state.force_deadline_ms.load(Ordering::SeqCst);
  assert!(
    deadline >= second + FORCE_QUIT_AFTER_MS,
    "the pair arms the force deadline at the second press"
  );
  // Tests never force-quit: settle the watchdog before the guard drops.
  guard.cancel();
}

#[test]
fn handling_every_observed_press_without_exiting_disarms() {
  let guard = ExitGuard::new();
  guard.observe_key(&ctrl_c());
  guard.observe_key(&ctrl_c());
  assert_ne!(
    guard.state.force_deadline_ms.load(Ordering::SeqCst),
    u64::MAX
  );
  guard.note_ctrl_c_handled();
  assert_ne!(
    guard.state.force_deadline_ms.load(Ordering::SeqCst),
    u64::MAX,
    "a handled press never clears the deadline of a queued one"
  );
  // The second handled press drained the pair without an exit
  // (autocomplete cancel, turn abort): disarm.
  guard.note_ctrl_c_handled();
  assert_eq!(
    guard.state.force_deadline_ms.load(Ordering::SeqCst),
    u64::MAX
  );
  guard.cancel();
}

#[test]
fn a_new_pair_re_arms_after_a_consumed_one() {
  let guard = ExitGuard::new();
  guard.observe_key(&ctrl_c());
  guard.note_ctrl_c_handled();
  assert_eq!(
    guard.state.force_deadline_ms.load(Ordering::SeqCst),
    u64::MAX
  );
  std::thread::sleep(Duration::from_millis(CTRL_C_WINDOW_MS + 10));
  guard.observe_key(&ctrl_c());
  assert_eq!(
    guard.state.force_deadline_ms.load(Ordering::SeqCst),
    u64::MAX
  );
  guard.observe_key(&ctrl_c());
  assert_ne!(
    guard.state.force_deadline_ms.load(Ordering::SeqCst),
    u64::MAX
  );
  guard.cancel();
}

#[test]
fn arming_keeps_the_earliest_deadline() {
  let guard = ExitGuard::new();
  guard.arm(10_000);
  guard.arm(5_000);
  assert_eq!(guard.state.force_deadline_ms.load(Ordering::SeqCst), 5_000);
  // A later arming never pushes the deadline out.
  guard.arm(9_000);
  assert_eq!(guard.state.force_deadline_ms.load(Ordering::SeqCst), 5_000);
  guard.cancel();
}

#[test]
fn arm_for_exit_arms_from_now() {
  let guard = ExitGuard::new();
  // Bracket the arming: a millisecond can tick on either side of it.
  let before = guard.ms(Instant::now());
  guard.arm_for_exit();
  let after = guard.ms(Instant::now());
  let deadline = guard.state.force_deadline_ms.load(Ordering::SeqCst);
  assert!(before + FORCE_QUIT_AFTER_MS <= deadline);
  assert!(deadline <= after + FORCE_QUIT_AFTER_MS);
  guard.cancel();
}

#[test]
fn cancel_settles_and_disarms() {
  let guard = ExitGuard::new();
  guard.observe_key(&ctrl_c());
  guard.observe_key(&ctrl_c());
  guard.cancel();
  assert!(guard.state.settled.load(Ordering::Acquire));
  assert_eq!(
    guard.state.force_deadline_ms.load(Ordering::SeqCst),
    u64::MAX
  );
}
