use super::*;

fn attempts() -> usize {
  RESTORE_ATTEMPTS.load(std::sync::atomic::Ordering::SeqCst)
}

#[test]
fn the_unwind_guard_fires_only_while_unwinding() {
  let _state = TEST_STATE_LOCK.lock();
  let before = attempts();
  {
    // A normal scope -- no unwind -- must stay silent: a live
    // surface restoring on its own would corrupt the running UI.
    let _guard = SurfaceRestore::armed();
  }
  assert_eq!(attempts(), before, "a normal drop never restores");
  let result = std::panic::catch_unwind(|| {
    let _guard = SurfaceRestore::armed();
    panic!("surface panic");
  });
  assert!(result.is_err(), "the probe panic must unwind");
  assert_eq!(
    attempts(),
    before + 1,
    "the unwind guard fired the one exit restore"
  );
}
