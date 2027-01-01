use super::*;

#[test]
fn refinement_source_is_attached_to_the_hidden_notice_only() {
  let result = RefinementResult {
    id: "refine_1".to_string(),
    summary: "add memory".to_string(),
    rationale: "seen twice".to_string(),
    expected_outcome: "recall".to_string(),
    applied_edits: vec![],
    harness_state_path: String::new(),
    rollback_of: None,
    scope: Some(HarnessScope::Local),
  };
  let outcome = create_refinement_outcome_message(&result);
  assert_eq!(outcome.custom_type, "refinement_outcome");
  assert!(outcome
    .details
    .as_ref()
    .is_some_and(|d| d.get("source").is_none()));
  assert!(outcome.display);
  let notice = create_refinement_notice_message(&result, RefinementSource::User);
  assert_eq!(notice.custom_type, "refinement_notice");
  assert!(!notice.display);
  assert!(notice
    .details
    .as_ref()
    .is_some_and(|d| d["source"] == "user"));
}

#[test]
fn auto_refine_gates_apply_overrides_and_clamp_the_interval() {
  // Partial block: the declared values win; the interval clamps to
  // at least 1 (TS `Math.max(1, ...)`).
  let raw = crate::resources::settings::AutoRefineSettings {
    enabled: Some(false),
    turn_interval: Some(0),
    compact: Some(false),
    cooldown_ms: Some(5),
  };
  assert_eq!(
    AutoRefineGates::from_settings(Some(&raw)),
    AutoRefineGates {
      enabled: false,
      turn_interval: 1,
      compact: false,
      cooldown_ms: 5,
    }
  );
}
