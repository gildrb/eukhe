use super::*;

#[test]
fn child_identity_is_deterministic_per_task() {
  let first = child_identity("parent", TaskId::from_number(7));
  assert_eq!(first, child_identity("parent", TaskId::from_number(7)));
  assert_ne!(first, child_identity("parent", TaskId::from_number(8)));
  assert_ne!(first, child_identity("other", TaskId::from_number(7)));
  assert!(first.rlm_child_id.starts_with("sub-"));
  assert_eq!(first.rlm_child_id.len(), 12);
  assert!(first.session_id.starts_with(&first.rlm_child_id[4..]));
  assert!(uuid::Uuid::parse_str(&first.session_id).is_ok());
}

#[test]
fn usage_delta_subtracts_the_attributed_total() {
  let previous = Usage {
    input: 10,
    output: 5,
    total_tokens: 15,
    cost: UsageCost {
      total: 0.5,
      ..UsageCost::default()
    },
    ..Usage::default()
  };
  let current = Usage {
    input: 25,
    output: 5,
    reasoning: Some(3),
    total_tokens: 33,
    cost: UsageCost {
      total: 1.25,
      ..UsageCost::default()
    },
    ..Usage::default()
  };
  assert_eq!(
    usage_delta(&current, &previous),
    Usage {
      input: 15,
      reasoning: Some(3),
      total_tokens: 18,
      cost: UsageCost {
        total: 0.75,
        ..UsageCost::default()
      },
      ..Usage::default()
    }
  );
  assert_eq!(usage_delta(&previous, &current), Usage::default());
}
