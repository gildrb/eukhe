use super::RuntimeKind;

#[test]
fn runtime_kind_round_trips_known_and_unknown_words() {
  let known = RuntimeKind::parse("subagent");
  assert_eq!(known, RuntimeKind::Subagent);
  assert_eq!(
    serde_json::to_string(&known).expect("serialize"),
    "\"subagent\""
  );
  let unknown = RuntimeKind::parse("cron-runner");
  assert_eq!(unknown, RuntimeKind::Other("cron-runner".to_owned()));
  assert_eq!(
    serde_json::to_string(&unknown).expect("serialize"),
    "\"cron-runner\""
  );
}
