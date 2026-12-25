use super::*;

#[test]
fn header_bag_null_removes_and_records() {
  let mut bag = HeaderBag::default();
  bag.set("X-Api-Key", Some("k"));
  bag.set("x-api-key", None);
  assert!(bag.get("x-api-key").is_none());
  assert!(bag.nulls.contains("x-api-key"));
  bag.set("Accept", Some("a"));
  bag.set("ACCEPT", Some("b"));
  assert_eq!(bag.get("accept"), Some("b"));
}
