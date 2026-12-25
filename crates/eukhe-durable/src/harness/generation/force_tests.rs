use eukhe_ai::types::{Model, ThinkingLevel};
use serde_json::json;

use super::{ForceEscalation, Forcing};
use crate::harness::types::ForcedTool;

/// A request under Anthropic's manual extended thinking sends no forced
/// choice, so its escalation has no native flag to escalate to; the
/// same model without thinking has one.
#[test]
fn manual_extended_thinking_has_no_native_forced_choice() {
  let model: Model = serde_json::from_value(json!({
      "id": "claude-sonnet-4-5",
      "name": "Claude Sonnet 4.5",
      "api": "anthropic-messages",
      "provider": "anthropic",
      "baseUrl": "https://api.anthropic.com",
      "reasoning": true,
      "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 200_000,
      "maxTokens": 64_000,
  }))
  .unwrap();
  let forced = ForcedTool {
    tool: "lookup".to_owned(),
    retries: 2,
  };
  let without = ForceEscalation {
    retries: 2,
    native: false,
    free: false,
  };
  assert_eq!(
    (
      Forcing::of(forced.clone(), &model, Some(ThinkingLevel::High)),
      Forcing::of(forced.clone(), &model, None),
    ),
    (
      Forcing {
        forced: forced.clone(),
        escalation: without,
      },
      Forcing {
        forced,
        escalation: ForceEscalation {
          native: true,
          ..without
        },
      },
    )
  );
}

#[test]
fn opus_5_5_has_no_native_forced_choice() {
  let model = eukhe_ai::providers::all::get_builtin_model("anthropic", "claude-opus-5-5")
    .expect("built-in Opus 5.5");
  let forced = ForcedTool {
    tool: "lookup".to_owned(),
    retries: 2,
  };
  assert!(
    !Forcing::of(forced, &model, Some(ThinkingLevel::High))
      .escalation
      .native
  );
}
