use super::*;

fn policy(trigger_tokens: Option<f64>) -> CompactionPolicy {
  CompactionPolicy {
    trigger_tokens,
    ..crate::harness::agent::DEFAULT_COMPACTION_POLICY
  }
}

#[test]
fn absolute_trigger_converts_only_within_the_window() {
  assert_eq!(
    threshold_reserve(&policy(Some(150_000.0)), 200_000),
    50_000.0
  );
  assert_eq!(threshold_reserve(&policy(Some(150_000.0)), 80_000), 0.0);
  assert_eq!(threshold_reserve(&policy(Some(150_000.0)), 0), 16_384.0);
}

#[test]
fn legacy_policy_keeps_its_reserve() {
  let policy = CompactionPolicy {
    reserve_tokens: 400.0,
    trigger_tokens: None,
    ..crate::harness::agent::DEFAULT_COMPACTION_POLICY
  };
  assert_eq!(threshold_reserve(&policy, 1_000), 400.0);
}
