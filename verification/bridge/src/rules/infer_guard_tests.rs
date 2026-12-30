use super::*;

/// Each chunk goes to the compiled core: a window of 8 cuts a two-chunk
/// block at its fourth repetition, period 2, and stays cut.
#[test]
fn the_guard_runs_in_the_compiled_core() {
  let mut guard = Guard::new(8);
  let fed: Vec<Option<Cut>> = [1, 2, 1, 2, 1, 2, 1, 2, 3]
    .into_iter()
    .map(|chunk| guard.feed(chunk))
    .collect();
  let cut = Some(Cut {
    chunks: 8,
    period: 2,
  });
  assert_eq!(fed, [None, None, None, None, None, None, None, cut, cut]);
}

/// The largest window Rust writes (`stream_repeat_limit` is a u32):
/// the core used to check every one of its 2^30 periods on each chunk
/// and stopped the process; no window is complete here, so no chunk
/// cuts.
#[test]
fn the_largest_window_reads_chunks() {
  let mut guard = Guard::new(u32::MAX);
  let fed: Vec<Option<Cut>> = [7, 7, 7, 7, 7]
    .into_iter()
    .map(|chunk| guard.feed(chunk))
    .collect();
  assert_eq!(fed, [None; 5]);
}
