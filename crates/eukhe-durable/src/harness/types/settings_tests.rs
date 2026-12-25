use super::*;

#[test]
fn old_policy_without_trigger_tokens_deserializes_as_legacy() {
  let policy = crate::harness::agent::DEFAULT_COMPACTION_POLICY;
  let mut value = serde_json::to_value(policy).expect("policy serializes");
  value
    .as_object_mut()
    .expect("policy object")
    .remove("triggerTokens");
  let restored: CompactionPolicy = serde_json::from_value(value).expect("old policy deserializes");
  assert_eq!(restored.trigger_tokens, None);
  assert_eq!(restored.reserve_tokens, policy.reserve_tokens);
}
