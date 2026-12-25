use super::*;

/// The verdict comes from the compiled core: a loopback quad and the
/// url crate's spelling of an IPv4-mapped loopback are refused, a
/// public name passes.
#[test]
fn the_core_refuses_literal_private_hosts() {
  let verdicts = ["127.0.0.1", "[::ffff:7f00:1]", "mcp.linear.app"]
    .map(|host| literal_private_or_loopback(host).expect("the core answers"));
  assert_eq!(verdicts, [true, true, false]);
}
