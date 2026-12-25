use super::{of, Range};

/// omp's extraction: the revision starts at the first digit after the
/// prefix, a size token is not a component, and a component past 255
/// ends the revision.
#[test]
fn a_revision_is_read_after_the_prefix_of_the_bare_name() {
  let ids = [
    "qwen3.8-27b",
    "Qwen/Qwen3.8-2.4T-A95B",
    "qwen3-32b",
    "qwen3-8b",
    "qwen3.5-122b-a10b",
    "qwen.qwen3-32b-v1:0",
    "accounts/fireworks/models/qwen3p8-max",
    "qwen-max",
    "qwen-plus-2025-01-25",
    "qwq-32b",
    "qwen35",
    "qwen3.800",
    "workers-ai/@cf/qwen/qwen3.8-27b",
  ];
  assert_eq!(
    ids.map(|id| of(id, "qwen")),
    [
      Some([3, 8, 0]),
      Some([3, 8, 2]),
      Some([3, 0, 0]),
      Some([3, 0, 0]),
      Some([3, 5, 0]),
      Some([3, 0, 0]),
      None,
      None,
      None,
      None,
      Some([35, 0, 0]),
      Some([3, 0, 0]),
      Some([3, 8, 0]),
    ]
  );
}

#[test]
fn a_range_is_a_conjunction_of_comparisons() {
  let below = Range::parse("<3.8").unwrap();
  let from = Range::parse(">=3.8").unwrap();
  let band = Range::parse(">=2.5 <4").unwrap();
  let exact = Range::parse("=3").unwrap();
  let after = Range::parse(">3.8 <=4.0.1").unwrap();
  let revisions = [[0, 0, 0], [3, 7, 9], [3, 8, 0], [4, 0, 1], [4, 0, 2]];
  assert_eq!(
    revisions.map(|revision| [
      below.holds(revision),
      from.holds(revision),
      band.holds(revision),
      exact.holds(revision),
      after.holds(revision),
    ]),
    [
      [true, false, false, false, false],
      [true, false, true, false, false],
      [false, true, true, false, false],
      [false, true, false, false, true],
      [false, true, false, false, false],
    ]
  );
  assert_eq!(
    ["", "3.8", ">=3-8", ">=1.2.3.4", ">=256"].map(|text| Range::parse(text).is_ok()),
    [false; 5]
  );
}
