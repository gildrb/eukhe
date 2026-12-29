use super::*;

/// The decision comes from the compiled core: window 10, reserve 2
/// (start 6, target 3), margin 3, keep 9, two entries of 1 and 3
/// tokens (newest first) and a cut that keeps the newest: after a turn
/// of 5 a request of 5 or 9 is under, after a turn of 6 a request of 6
/// compacts early as the cut brings it to the target, after a turn of
/// 9 it blocks, and a request of 11 blocks after any turn; without a
/// cut nothing compacts. Reserve and margin round up, NaN reads 0.
#[test]
fn the_compaction_plan_comes_from_the_compiled_core() {
  let policy = Compaction {
    enabled: true,
    window: 10,
    reserve: 2,
    margin: 3,
    keep: 9,
  };
  let range = |tokens, last, cuts| Range {
    tokens,
    last,
    sizes: &[1, 3],
    cuts,
    full: 2,
  };
  let cut = |over| Plan { over, cut: Some(1) };
  assert_eq!(
    (
      [(5, 5), (9, 5), (6, 6), (9, 9), (11, 0)].map(|(tokens, last)| policy.plan(&range(
        tokens,
        last,
        &[1]
      ))),
      policy.plan(&range(9, 9, &[])),
      [whole(2.5), whole(-2.5), whole(f64::NAN), whole(-0.5)],
    ),
    (
      [
        cut(Over::Under),
        cut(Over::Under),
        cut(Over::Background),
        cut(Over::Blocking),
        cut(Over::Blocking)
      ],
      Plan {
        over: Over::Under,
        cut: None
      },
      [3, -2, 0, 0],
    )
  );
}
