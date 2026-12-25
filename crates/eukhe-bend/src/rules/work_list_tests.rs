use super::*;

/// The table comes from the compiled core: no items and all done
/// finish; every item not done is left, in order.
#[test]
fn the_core_stops_on_every_item_not_done() {
  assert_eq!(
    [
      outcome(&[]),
      outcome(&[true, true]),
      outcome(&[true, false, true, false]),
      outcome(&[false]),
    ],
    [
      Outcome::Finished,
      Outcome::Finished,
      Outcome::Stopped { left: vec![1, 3] },
      Outcome::Stopped { left: vec![0] },
    ]
  );
}
