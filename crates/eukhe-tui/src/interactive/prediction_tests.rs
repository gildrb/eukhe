use super::*;

#[test]
fn history_follows_the_most_recent_matching_transition() {
  let history = ["test", "review it", "test", "fix it", "test"].map(str::to_owned);
  assert_eq!(continuation(&history, "test").as_deref(), Some("review it"));
  assert_eq!(continuation(&history, "unrelated"), None);
  assert_eq!(clean("one\ntwo"), None);
  assert_eq!(clean("<next>"), None);
  assert_eq!(tail("日本語", 5), "語");
}
