use super::*;

/// With no backlog a frame shows nothing new; a shrunk text never
/// shows more than it holds.
#[test]
fn a_frame_without_backlog_and_a_shrink_keep_the_pace_behind() {
  let mut pace = Pace::default();
  pace.frame(PaceRate::DEFAULT, 0);
  assert_eq!(pace, Pace::default());
  pace.frame(PaceRate { min: 8, lag: 0 }, 10);
  pace.shrink_to(5);
  assert_eq!(pace, Pace { recv: 5, shown: 5 });
}

/// The largest lag and minimum (`terminal.streamPace` at its maximum)
/// reach the core saturated: the lag reveals `min` a frame, the
/// minimum the whole backlog, and no number overflows.
#[test]
fn the_largest_lag_reveals_the_minimum() {
  let mut pace = Pace::default();
  pace.frame(
    PaceRate {
      min: 2,
      lag: usize::MAX,
    },
    10,
  );
  assert_eq!(pace, Pace { recv: 10, shown: 2 });
  pace.frame(
    PaceRate {
      min: usize::MAX,
      lag: usize::MAX,
    },
    0,
  );
  assert_eq!(
    pace,
    Pace {
      recv: 10,
      shown: 10
    }
  );
}
