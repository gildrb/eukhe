use super::*;

/// Each verdict comes from the compiled core, in its order: another
/// uid first, then no record, then another pid.
#[test]
fn the_server_rule_comes_from_the_compiled_core() {
  assert_eq!(
    [
      server_verdict(1000, 1000, 4242, 4242),
      server_verdict(1001, 1000, 4242, 4242),
      server_verdict(1001, 1000, 4242, 0),
      server_verdict(1000, 1000, 4242, 0),
      server_verdict(1000, 1000, 0, 0),
      server_verdict(1000, 1000, 4243, 4242),
    ],
    [
      ServerVerdict::Served,
      ServerVerdict::OtherUid,
      ServerVerdict::OtherUid,
      ServerVerdict::NoRecord,
      ServerVerdict::NoRecord,
      ServerVerdict::OtherPid,
    ]
  );
}
