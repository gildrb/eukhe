use super::*;

/// The count comes from the compiled core: 10 messages, 3 verbatim (end
/// 7) keep the lines at 0, 4 and 6 (6 straddles end), not 7; a window
/// past the chat keeps nothing; no window keeps every line; only
/// leading lines count.
#[test]
fn the_core_keeps_the_history_before_the_transcript() {
  assert_eq!(
    [
      history_lines(10, 3, &[0, 4, 6, 7]),
      history_lines(10, 3, &[0, 8]),
      history_lines(5, 9, &[0, 1]),
      history_lines(10, 0, &[0, 4, 8]),
      history_lines(10, 3, &[8, 0]),
      history_lines(4, 0, &[]),
    ],
    [3, 1, 0, 3, 0, 0]
  );
}
