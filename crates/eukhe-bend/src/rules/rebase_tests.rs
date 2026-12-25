use super::*;

fn edit(start: usize, end: usize, lines: &[u64]) -> LineEdit {
  LineEdit {
    start,
    end,
    lines: lines.to_vec(),
  }
}

/// The core carries a stale edit past a head change, refuses an edit
/// whose lines the head changed, and refuses a repeated alignment.
#[test]
fn the_core_rebases_line_edits() {
  assert_eq!(
    [
      rebase(
        &[1, 2, 3, 4, 5, 6],
        &[1, 2, 3, 4, 7, 5, 6],
        &[edit(1, 2, &[8]), edit(5, 6, &[9])]
      ),
      rebase(&[1, 2, 3], &[1, 6, 3], &[edit(1, 2, &[7])]),
      rebase(&[1, 1, 1, 1], &[1, 1, 1, 1, 1], &[edit(1, 2, &[9])]),
    ],
    [
      Outcome::Rebased(vec![edit(1, 2, &[8]), edit(6, 7, &[9])]),
      Outcome::Conflict(Refusal::Moved { edit: 0 }),
      Outcome::Conflict(Refusal::Ambiguous { edit: 0 }),
    ]
  );
}
