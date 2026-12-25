use super::*;

#[test]
fn matches_the_ts_hash() {
  // Values computed with the TS implementation under node.
  assert_eq!(short_hash(""), "k4n83c7h0j2b");
  assert_eq!(short_hash("hello"), "1h6qa0qrowduu");
  assert_eq!(short_hash("🙈 émoji"), "ynga8k1dfjjuz");
}
