use super::*;
use eukhe_types::ai::{AssistantContentBlock, TextContent};

fn text_message(text: &str) -> AssistantMessage {
  AssistantMessage {
    content: vec![AssistantContentBlock::Text(TextContent {
      text: text.into(),
      text_signature: None,
      rest: serde_json::Map::default(),
      cache_breakpoint: None,
    })],
    api: Api::parse("openai-completions"),
    provider: "test".to_string(),
    model: "m".into(),
    response_model: None,
    response_id: None,
    diagnostics: None,
    usage: eukhe_types::ai::Usage::default(),
    stop_reason: eukhe_types::ai::StopReason::Stop,
    stop_reason_raw: None,
    error_message: None,
    timestamp: 0,
    timing: None,
    rest: serde_json::Map::default(),
  }
}

fn seam(text: &str) -> RefinerFn {
  let text = text.to_string();
  Box::new(move |_model, _system, _prompt| {
    let text = text;
    Box::pin(async move { Ok(text_message(&text)) })
  })
}

fn review_seam(text: &str) -> ReviewFn {
  let text = text.to_string();
  Box::new(move |_prompt| Box::pin(async move { Ok(text) }))
}

/// The review prompt opens with the review gate's instructions (TS
/// sends them as the review's system prompt; here the review continues
/// the conversation, so they lead its last user message); the plan
/// carries the `/refine` subsystem prompt as its system prompt.
#[tokio::test]
async fn review_and_plan_carry_their_own_system_prompts() {
  let model = test_model();
  // The review seam records its prompt in a shared cell.
  let review_prompts: std::sync::Arc<std::sync::Mutex<Vec<String>>> =
    std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
  let review_recorder = std::sync::Arc::clone(&review_prompts);
  let review_call: ReviewFn = Box::new(move |prompt| {
    review_recorder.lock().unwrap().push(prompt);
    Box::pin(async move { Ok(r#"{"shouldRefine": false, "rationale": "no"}"#.to_string()) })
  });
  let review = review_auto_refine(
    &super::super::empty_harness_state(),
    &AutoRefineReviewContext {
      reason: "compact".to_string(),
      turns_since_last_review: 0,
    },
    review_call,
  )
  .await
  .unwrap();
  assert!(!review.should_refine);
  let prompts = review_prompts.lock().unwrap().clone();
  assert_eq!(prompts.len(), 1);
  assert!(prompts[0].starts_with(AUTO_REFINE_REVIEW_SYSTEM_PROMPT));
  assert!(prompts[0]
    .contains("<trigger>\ncompact; 0 assistant turns since last auto-refine review\n</trigger>"));
  // The plan seam likewise.
  let plan_systems: std::sync::Arc<std::sync::Mutex<Vec<&'static str>>> =
    std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
  let plan_recorder = std::sync::Arc::clone(&plan_systems);
  let reply = r#"{"summary":"s","edits":[]}"#.to_string();
  let plan_call: RefinerFn = Box::new(move |_model, system, _prompt| {
    plan_recorder.lock().unwrap().push(system);
    let reply = reply;
    Box::pin(async move { Ok(text_message(&reply)) })
  });
  let state = super::super::empty_harness_state();
  plan_refinement(
    &[],
    &state,
    &[],
    &model,
    &RefineOptions::default(),
    plan_call,
  )
  .await
  .unwrap();
  assert_eq!(
    *plan_systems.lock().unwrap(),
    vec![REFINEMENT_SYSTEM_PROMPT]
  );
}

#[test]
fn refinement_ids_are_canonical() {
  let id = generate_refinement_id();
  assert!(id.starts_with("refine_"));
  assert!(id["refine_".len()..]
    .chars()
    .all(|char| char.is_ascii_digit()));
}

#[test]
fn overview_and_history_sections() {
  let mut state = super::super::empty_harness_state();
  state
    .entries
    .get_mut(&RefinementKind::Memory)
    .unwrap()
    .insert(
      "m1".to_string(),
      super::super::HarnessEntry {
        id: "m1".to_string(),
        kind: RefinementKind::Memory,
        title: "Fact".to_string(),
        content: "builds are   green".to_string(),
        path: "/m/m1".to_string(),
        scope: Some(HarnessScope::Local),
        reference: serde_json::Map::default(),
        arguments: serde_json::Map::default(),
        metadata: serde_json::Map::default(),
        source: "test".to_string(),
        created_at: String::new(),
        updated_at: String::new(),
        version: 0,
      },
    );
  let overview = overview_for_prompt(&state, HarnessMemory::Harness);
  assert!(overview.contains("memory: 1"));
  assert!(overview.contains("- [local:m1] Fact (/m/m1, v0): builds are green"));
  // A chat-memory session's refiner never sees memories or prompt
  // notes: they are not part of its harness.
  let chat_overview = overview_for_prompt(&state, HarnessMemory::Chat);
  assert!(!chat_overview.contains("builds are green"));
  assert!(!chat_overview.contains("memory: "));
  assert!(chat_overview.contains("skill: 0"));
  assert_eq!(history_for_prompt(&[]), "No prior refinement history.");
}

#[tokio::test]
async fn plan_parses_proposal_and_rolls_back() {
  let state = super::super::empty_harness_state();
  let reply = r#"{"summary":"note it","rationale":"seen twice","expectedOutcome":"recall","edits":[{"action":"create","kind":"memory","id":"m2","title":"Note","content":"value"}]}"#;
  let plan = plan_refinement(
    &[],
    &state,
    &[],
    &test_model(),
    &RefineOptions::default(),
    seam(reply),
  )
  .await
  .unwrap();
  assert_eq!(plan.proposal.summary, "note it");
  assert_eq!(plan.proposal.edits.len(), 1);
  // Rollback path finds the target and builds the inverse proposal.
  let mut history_state = state.clone();
  let result = apply_refinement_proposal(
    &mut history_state,
    &RefinementProposal {
      summary: "add".to_string(),
      ..Default::default()
    },
    ApplyOptions {
      id: "refine_target".to_string(),
      rollback_of: None,
      scope: Some(HarnessScope::Local),
      baseline_state: None,
      factory_enabled: false,
      memory: HarnessMemory::Harness,
    },
  );
  let rollback = plan_refinement(
    &[],
    &state,
    &[result],
    &test_model(),
    &RefineOptions {
      rollback_id: Some("refine_target".to_string()),
      ..Default::default()
    },
    seam("{}"),
  )
  .await
  .unwrap();
  assert_eq!(rollback.rollback_of.as_deref(), Some("refine_target"));
  assert_eq!(rollback.proposal.edits.len(), 0); // the seeded result applied no edits, so nothing inverts
                                                // Unknown rollback target errors.
  let missing = plan_refinement(
    &[],
    &state,
    &[],
    &test_model(),
    &RefineOptions {
      rollback_id: Some("nope".to_string()),
      ..Default::default()
    },
    seam("{}"),
  )
  .await;
  assert!(missing.is_err());
}

#[tokio::test]
async fn auto_refine_review_parses_verdict() {
  let state = super::super::empty_harness_state();
  let review = review_auto_refine(
    &state,
    &AutoRefineReviewContext {
      reason: "checkpoint".to_string(),
      turns_since_last_review: 4,
    },
    review_seam(
      r#"{"shouldRefine":true,"rationale":"pattern seen","instructions":"note the tactic"}"#,
    ),
  )
  .await
  .unwrap();
  assert!(review.should_refine);
  assert_eq!(review.rationale, "pattern seen");
  assert_eq!(review.instructions.as_deref(), Some("note the tactic"));
  let rejected = review_auto_refine(
    &state,
    &AutoRefineReviewContext {
      reason: "checkpoint".to_string(),
      turns_since_last_review: 1,
    },
    review_seam(r#"{"shouldRefine":false}"#),
  )
  .await
  .unwrap();
  assert!(!rejected.should_refine);
  assert_eq!(rejected.rationale, "No rationale provided.");
  assert_eq!(rejected.instructions, None);
}

#[tokio::test]
async fn automatic_memory_ignores_behavior_edits_and_cannot_promote_or_delete() {
  let mut state = super::super::empty_harness_state();
  let reply = r#"{"summary":"change defaults","edits":[
    {"action":"create","kind":"skill","id":"skill","title":"Tool","content":"run","reference":{"type":"python","import":"x","callable":"y"},"arguments":{}},
    {"action":"create","kind":"prompt","title":"Rule","content":"change behavior"},
    {"action":"create","kind":"subagent","title":"Worker","content":"delegate"},
    {"action":"create","kind":"factory","title":"Flow","content":"run","arguments":{"dag":{}}},
    {"action":"create","kind":"memory","id":"global:test","title":"Test","content":"overwrite"},
    {"action":"create","kind":"memory","id":"local:test","title":"Build","content":"make builds this workspace","metadata":{"scope":"global"}},
    {"action":"delete","kind":"memory","id":"test"}
  ]}"#;
  let plan = plan_session_memory(
    &[],
    &state,
    &test_model(),
    &AutoRefineReview::default(),
    seam(reply),
  )
  .await
  .unwrap();
  let result = apply_refinement_plan(&mut state, plan, &RefineOptions::default(), None, true);
  assert_eq!(result.scope, Some(HarnessScope::Local));
  assert_eq!(result.applied_edits.len(), 1);
  let fact = &state.entries[&RefinementKind::Memory]["test"];
  assert_eq!(fact.content, "make builds this workspace");
  assert!(fact.metadata.is_empty());
}

use eukhe_types::pi_ai::Api;

fn test_model() -> eukhe_types::ai::Model {
  eukhe_types::ai::Model {
    id: "test".into(),
    name: "test".into(),
    api: Api::parse("openai-completions"),
    provider: "test".to_string(),
    base_url: "https://example.invalid".to_string(),
    reasoning: false,
    thinking_level_map: None,
    input: vec![],
    cost: eukhe_types::ai::ModelCost {
      input: 0.0.into(),
      output: 0.0.into(),
      cache_read: 0.0.into(),
      cache_write: 0.0.into(),
    },
    context_window: 100_000,
    max_tokens: 8_000,
    max_tokens_explicit: false,
    featured: None,
    headers: None,
    compat: None,
    int: None,
    tps: None,
  }
}
