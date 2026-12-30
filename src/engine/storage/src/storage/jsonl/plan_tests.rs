use super::{tail, Act, Plan, Tail};
use eukhe_bend::wire::NAT_MAX;

#[test]
fn an_open_asks_the_compiled_core() {
  assert_eq!(tail(10, Some(4)).unwrap(), Tail::Torn(5));
}

/// The laws of `tail` quantify over unbounded Nats; the runtime's Nat
/// stops at 2^48 - 1. These are the sizes Rust sends: a 128 KiB file and
/// files of the largest length the wire carries.
#[test]
fn an_open_of_any_size_the_wire_carries() {
  let max = usize::try_from(NAT_MAX).unwrap();
  assert_eq!(tail(131_072, Some(131_071)).unwrap(), Tail::Whole);
  assert_eq!(tail(max, Some(max - 1)).unwrap(), Tail::Whole);
  assert_eq!(tail(max, Some(max - 2)).unwrap(), Tail::Torn(max - 1));
  assert_eq!(tail(max, Some(max)).unwrap(), Tail::Odd);
  assert_eq!(tail(max, None).unwrap(), Tail::Torn(0));
}

#[test]
fn a_plan_asks_the_compiled_core() {
  let (mut plan, opening) = Plan::open(true).unwrap();
  assert_eq!(opening, vec![Act::FlushParent]);
  assert_eq!(
    plan.commit(&[true, false]).unwrap(),
    vec![
      Act::AppendSide(0),
      Act::AppendSide(1),
      Act::FlushSide(0),
      Act::FlushSide(1),
      Act::FlushDir,
      Act::AppendMain,
      Act::FlushMain,
      Act::FlushDir,
      Act::Ack,
    ]
  );
}
