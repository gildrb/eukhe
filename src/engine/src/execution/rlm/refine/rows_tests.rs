use super::*;

#[test]
fn refinement_messages_match_wire_shape() {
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
  assert_eq!(outcome.text, "Refinement complete: add memory");
  assert!(outcome.display);
  let notice = create_refinement_notice_message(&result, RefinementSource::User);
  assert_eq!(notice.custom_type, "refinement_notice");
  assert!(!notice.display);
  assert_eq!(notice.text, "[user-refinement]\n\nadd memory");
}

#[test]
fn auto_refine_gates_resolve_the_ts_defaults_and_clamps() {
  // Absent block: the product defaults.
  assert_eq!(
    AutoRefineGates::from_settings(None),
    AutoRefineGates {
      enabled: true,
      turn_interval: 25,
      compact: true,
      cooldown_ms: 20 * 60 * 1000,
    }
  );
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
