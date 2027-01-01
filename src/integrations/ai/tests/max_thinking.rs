use eukhe_ai::models::{clamp_thinking_level, get_supported_thinking_levels};
use eukhe_types::pi_ai::{Model, ModelThinkingLevel};
use serde_json::json;

fn levels(model: &Model) -> Vec<&'static str> {
  get_supported_thinking_levels(model)
    .into_iter()
    .map(ModelThinkingLevel::as_str)
    .collect()
}

fn completions_model(id: &str, name: &str, thinking_level_map: Option<serde_json::Value>) -> Model {
  let mut value = json!({
      "id": id,
      "name": name,
      "api": "openai-completions",
      "provider": "test",
      "baseUrl": "https://example.com/v1",
      "reasoning": true,
      "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 128_000,
      "maxTokens": 4096,
  });
  if let Some(map) = thinking_level_map {
    value["thinkingLevelMap"] = map;
  }
  serde_json::from_value(value).expect("model")
}

#[test]
fn is_opt_in_for_ordinary_reasoning_models() {
  let model = completions_model("ordinary-reasoning", "Ordinary Reasoning", None);

  assert_eq!(levels(&model), ["off", "minimal", "low", "medium", "high"]);
  assert_eq!(
    clamp_thinking_level(&model, ModelThinkingLevel::Max),
    ModelThinkingLevel::High
  );
}

#[test]
fn supports_a_hole_between_high_and_max() {
  let model = completions_model(
    "high-and-max",
    "High and Max",
    Some(json!({ "xhigh": null, "max": "max" })),
  );

  assert_eq!(
    levels(&model),
    ["off", "minimal", "low", "medium", "high", "max"]
  );
  assert_eq!(
    clamp_thinking_level(&model, ModelThinkingLevel::Xhigh),
    ModelThinkingLevel::Max
  );
}
