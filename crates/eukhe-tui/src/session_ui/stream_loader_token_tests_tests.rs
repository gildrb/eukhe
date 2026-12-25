use super::{format_rate, LoaderTokenTracker, SpeedStats};

/// The live count derives from the streamed message, so coalesced
/// frames (one latest-snapshot wire frame per flush tick) count the
/// full streamed output -- a per-delta sum would undercount them ~20x.
#[test]
fn coalesced_frames_count_from_the_message_not_deltas() {
  let mut tracker = LoaderTokenTracker::default();
  tracker.reset();
  // The worker counted the message's output at 115 tokens.
  assert_eq!(tracker.apply_streaming(0, Some(115)), 115);
  // A frame the worker did not count keeps the last count.
  assert_eq!(tracker.apply_streaming(0, None), 115);
  // A provider that reports usage upfront wins over a lower count.
  assert_eq!(tracker.apply_streaming(600, Some(130)), 600);
  // Settle banks the reported usage, then the live state is empty.
  tracker.settle(600);
  assert_eq!(tracker.current(), 600);
}

/// Settling without reported usage banks the worker's last count (TS
/// `usage.output > 0 ? usage.output : estimatedStreamingTokens()`).
#[test]
fn settle_without_usage_banks_the_last_count() {
  let mut tracker = LoaderTokenTracker::default();
  tracker.reset();
  assert_eq!(tracker.apply_streaming(0, Some(116)), 116);
  tracker.settle(0);
  assert_eq!(tracker.current(), 116);
}

/// A new message resets the live state but keeps the run's completed
/// count; `agent_start` resets the whole tracker (TS `reset`).
#[test]
fn message_start_resets_the_live_state_and_agent_start_the_run() {
  let mut tracker = LoaderTokenTracker::default();
  tracker.reset();
  assert_eq!(tracker.apply_streaming(0, Some(229)), 229);
  tracker.settle(0);
  tracker.start_message();
  // The live count rides on the run's completed count: 229 banked
  // plus the new message's reported 50.
  assert_eq!(tracker.apply_streaming(50, Some(2)), 279);
  tracker.settle(50);
  assert_eq!(tracker.current(), 279);
  tracker.reset();
  assert_eq!(tracker.current(), 0);
}

/// TS `formatRate`: whole numbers at 100 tok/s and above, one decimal
/// below.
#[test]
fn format_rate_matches_the_ts_boundaries() {
  assert_eq!(format_rate(150.0), "150");
  assert_eq!(format_rate(100.0), "100");
  assert_eq!(format_rate(99.96), "100.0");
  assert_eq!(format_rate(12.34), "12.3");
  assert_eq!(format_rate(0.5), "0.5");
}

/// The session average sums tokens over the summed wall-clock span (TS
/// `speedStats`); it only reads once a positive-span sample exists.
#[test]
fn speed_stats_average_rate_sums_tokens_over_spans() {
  let mut stats = SpeedStats {
    tokens: 300,
    duration_ms: 1500,
    samples: 1,
  };
  assert!((stats.average_rate() - 200.0).abs() < f64::EPSILON);
  stats.tokens += 100;
  stats.duration_ms += 500;
  assert!((stats.average_rate() - 200.0).abs() < f64::EPSILON);
}
