use super::{choose, Choice, Why};

/// The choice comes from the compiled core (the rule itself is pinned
/// by `laws/fallback.bend`).
#[test]
fn the_core_chooses_the_first_untried_candidate_then_default() {
  let failed = |failures| Why::Failed {
    failures,
    retries: 2,
  };
  assert_eq!(
    [
      choose(failed(2), &[4, 7], &[], &[0]).unwrap(),
      choose(failed(3), &[4, 7], &[9], &[0, 4]).unwrap(),
      choose(Why::Login, &[], &[], &[0]).unwrap(),
      choose(Why::Login, &[4], &[4, 6], &[0, 4]).unwrap(),
      choose(failed(3), &[], &[], &[0]).unwrap(),
      choose(Why::Quota { until_ms: 99 }, &[5], &[], &[0, 5]).unwrap(),
      choose(Why::Quota { until_ms: 99 }, &[5], &[], &[0]).unwrap(),
      choose(Why::Unset, &[3, 1], &[], &[]).unwrap(),
    ],
    [
      Choice::Keep,
      Choice::Switch(7),
      Choice::End(Why::Login),
      Choice::Switch(6),
      Choice::End(failed(3)),
      Choice::Hold { until_ms: 99 },
      Choice::Switch(5),
      Choice::Switch(3),
    ]
  );
}
