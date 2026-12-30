use super::*;

/// The boundary the select arms is always the current phase's
/// 80ms edge -- the wake must precede the phase change it observes
/// (an off-by-one parks the loop for a whole boundary). Samples sit
/// at least a millisecond inside their phase because `Instant`
/// round-trips can lose sub-millisecond ticks on the platform
/// clock, and the phase is floored from whole milliseconds.
#[test]
fn spinner_deadline_is_the_current_phase_edge() {
  let started = std::time::Instant::now();
  let at = |ms: u64| started + Duration::from_millis(ms);
  assert_eq!(next_spinner_deadline(started, started), at(80));
  assert_eq!(next_spinner_deadline(started, at(1)), at(80));
  assert_eq!(next_spinner_deadline(started, at(79)), at(80));
  assert_eq!(next_spinner_deadline(started, at(81)), at(160));
  assert_eq!(next_spinner_deadline(started, at(161)), at(240));
  assert_eq!(next_spinner_deadline(started, at(239)), at(240));
}
