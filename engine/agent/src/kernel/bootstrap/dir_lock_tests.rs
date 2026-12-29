use super::*;

/// The sweep's and the attempt's verdicts come from the compiled core:
/// a dead attempt's candidate and stale lock go, a live one's and any
/// other file stay; a lock naming no owner frees past 30 s, not at it.
#[test]
fn the_lock_verdicts_come_from_the_compiled_core() {
  let files = [
    Leftover::Candidate(false),
    Leftover::Candidate(true),
    Leftover::Aside(false),
    Leftover::Other,
  ];
  assert_eq!(
    (
      keeps(&files).expect("the sweep"),
      verdict(Seen::NoOwner(Some(30_001))).expect("an old lock"),
      verdict(Seen::NoOwner(Some(30_000))).expect("a young lock"),
    ),
    (vec![false, true, false, true], Verdict::Free, Verdict::Busy)
  );
}
