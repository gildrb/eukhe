use eukhe_types::pi_ai::{Model, ModelThinkingLevel};
use serde_json::{json, Value};

use super::{
  clamp_thinking_level, get_supported_thinking_levels, registry_clamp_thinking_level,
  registry_thinking_levels,
};

fn json_model(provider: &str, id: &str, reasoning: bool, map: Option<Value>) -> Value {
  let mut value = json!({
      "id": id, "name": id, "api": "openai-completions", "provider": provider,
      "baseUrl": "http://10.0.0.7:18020/v1", "reasoning": reasoning, "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 128_000, "maxTokens": 4096,
  });
  if let Some(map) = map {
    value["thinkingLevelMap"] = map;
  }
  value
}

fn model(provider: &str, id: &str, reasoning: bool, map: Option<Value>) -> Model {
  serde_json::from_value(json_model(provider, id, reasoning, map)).unwrap()
}

/// The ladder of each source: the family rule of a custom provider
/// (Qwen 3.8 and before 3.8), the default ladder (a built-in provider,
/// no family), the plain default (no reasoning).
#[test]
fn a_model_offers_the_ladder_of_its_highest_source() {
  use ModelThinkingLevel::{High, Low, Medium, Minimal, Off, Xhigh};
  let models = [
    model("local", "qwen3.8-27b", true, None),
    model("local", "qwen3-32b", true, None),
    model("groq", "qwen3.8-27b", true, None),
    model("local", "llama-4", true, None),
    model("local", "qwen3.8-27b", false, None),
    model(
      "local",
      "qwen3.8-27b",
      true,
      Some(json!({ "high": null, "max": "max" })),
    ),
  ];
  assert_eq!(
    models.each_ref().map(get_supported_thinking_levels),
    [
      vec![Off, Low, Medium, Xhigh],
      vec![Off, High],
      vec![Off, Minimal, Low, Medium, High],
      vec![Off, Minimal, Low, Medium, High],
      vec![Off],
      vec![Off, Minimal, Low, Medium, ModelThinkingLevel::Max],
    ]
  );
  let local_model = &models[0];
  assert_eq!(
    [Minimal, High, ModelThinkingLevel::Max].map(|level| clamp_thinking_level(local_model, level)),
    [Low, Xhigh, Xhigh]
  );
}

/// The registry model type reads the same sources; its map makes it
/// reason even with the flag off (#2858).
#[test]
fn a_registry_model_offers_the_same_ladder() {
  use ModelThinkingLevel::{High, Low, Medium, Minimal, Off, Xhigh};
  let registry = |provider: &str, id: &str, reasoning: bool, map: Option<Value>| {
    serde_json::from_value::<eukhe_types::ai::Model>(json_model(provider, id, reasoning, map))
      .unwrap()
  };
  let local_model = registry("local", "qwen3.8-27b", true, None);
  let addressed = registry(
    "openai",
    "gpt-5.3-chat-latest",
    false,
    Some(json!({ "xhigh": "xhigh" })),
  );
  assert_eq!(
    (
      registry_thinking_levels(&local_model),
      registry_thinking_levels(&addressed),
      registry_clamp_thinking_level(&local_model, High),
    ),
    (
      vec![Off, Low, Medium, Xhigh],
      vec![Off, Minimal, Low, Medium, High, Xhigh],
      Xhigh,
    )
  );
}
