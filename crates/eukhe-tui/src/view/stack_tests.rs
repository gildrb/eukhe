use super::*;

/// Children that overflow the viewport are cut at its bottom; the
/// ones after the bottom get no rows.
#[test]
fn children_past_the_bottom_are_clipped() {
  let row = |text: &str| vec![crate::Span::raw(text.to_string())];
  assert_eq!(
    stack_rows(
      vec![vec![row("a")], vec![row("b"), row("c")], vec![row("d")]],
      2
    ),
    [row("a"), row("b")]
  );
}

/// The heights the core adds up stay within the rows, however many
/// children there are and however tall each one is (a sum past the
/// compiled core's 2^48-1 would stop the process), and each child
/// keeps the rows it shows.
#[test]
fn heights_sent_add_up_to_at_most_the_rows() {
  let tall = [NAT_MAX, NAT_MAX, 3, NAT_MAX];
  assert_eq!(cut_heights(tall.into_iter(), NAT_MAX), [NAT_MAX, 0, 0, 0]);
  assert_eq!(cut_heights([2, 5, 1, 4].into_iter(), 6), [2, 4, 0, 0]);
  assert_eq!(cut_heights([1, 2].into_iter(), 6), [1, 2]);
}
