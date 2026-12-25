use super::*;

/// The budget comes from the compiled core: after one placed mark three
/// wanted marks fit and an unwanted one spends nothing; four marked
/// blocks are too many, three are not.
#[test]
fn the_core_decides_the_cache_marks() {
  assert_eq!(
    (
      grant(1, [true, false, true, true, true]),
      excess(3),
      excess(4)
    ),
    (
      [true, false, true, true, false],
      None,
      Some(
        "Too many cache breakpoints: the request marks 4 blocks, at most 3 are allowed".to_owned()
      )
    )
  );
}
