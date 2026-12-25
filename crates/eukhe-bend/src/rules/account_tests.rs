use super::{choose, Choice, Mark};

/// The choice comes from the compiled core (the rule itself is pinned
/// by `laws/account.bend`).
#[test]
fn the_core_chooses_the_first_usable_account() {
  let until = |until_ms| Mark::Until { until_ms };
  assert_eq!(
    [
      choose(10, 25, 1, &[Mark::Dead, until(50), Mark::Free]).unwrap(),
      choose(10, 25, 1, &[until(40), until(30)]).unwrap(),
      choose(10, 25, 0, &[until(40), until(30)]).unwrap(),
      choose(10, 25, 1, &[Mark::Dead]).unwrap(),
    ],
    [
      Choice::Use(2),
      Choice::Hold {
        at: 1,
        until_ms: 30
      },
      Choice::Quota {
        at: 1,
        until_ms: 30
      },
      Choice::Login,
    ]
  );
}
