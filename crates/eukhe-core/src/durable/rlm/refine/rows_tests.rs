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
  let raw = crate::settings::AutoRefineSettings {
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

#[test]
fn auto_refine_instructions_compose_the_ts_text() {
  let review = AutoRefineReview {
    should_refine: true,
    rationale: "reusable tactic".to_string(),
    instructions: Some("record it".to_string()),
  };
  assert_eq!(
            auto_refine_instructions("compact", &review),
            "Automatic refine review triggered by compact. Only create/update/delete local harness entries if there is clear evidence that should help this session continue. Prefer an empty edits array over speculative or one-off memories. Do not promote anything global unless explicitly requested. Reviewer rationale: reusable tactic

Reviewer instructions: record it"
        );
  let bare = AutoRefineReview {
    should_refine: true,
    rationale: "reusable tactic".to_string(),
    instructions: None,
  };
  assert_eq!(
            auto_refine_instructions("compact", &bare),
            "Automatic refine review triggered by compact. Only create/update/delete local harness entries if there is clear evidence that should help this session continue. Prefer an empty edits array over speculative or one-off memories. Do not promote anything global unless explicitly requested. Reviewer rationale: reusable tactic"
        );
}
