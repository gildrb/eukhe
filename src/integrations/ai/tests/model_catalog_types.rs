mod common;

use common::assert_match_object;
use eukhe_ai::providers::github_copilot_models::GITHUB_COPILOT_MODELS;
use eukhe_types::pi_ai::Model;

fn copilot(id: &str) -> &'static Model {
  GITHUB_COPILOT_MODELS.get(id).expect("copilot model")
}

#[test]
fn routes_all_github_copilot_gpt_models_through_the_responses_api() {
  let gpt_models: Vec<&Model> = GITHUB_COPILOT_MODELS
    .values()
    .filter(|model| model.id.starts_with("gpt-"))
    .collect();
  assert_ne!(gpt_models, [] as [&eukhe_ai::types::Model; 0]);
  assert!(gpt_models
    .iter()
    .all(|model| model.api.as_str() == "openai-responses"));
  assert_eq!(copilot("gpt-6-astra").api.as_str(), "openai-responses");
  for model_id in ["gpt-6-sol", "gpt-6-luna"] {
    let model = copilot(model_id);
    assert_eq!(model.api.as_str(), "openai-responses");
    assert_match_object(
      model,
      &serde_json::json!({
          "api": "openai-responses",
          "contextWindow": 1_000_000,
          "maxTokens": 128_000,
          "thinkingLevelMap": { "off": "none", "max": "max" },
      }),
    );
  }
}

#[test]
fn the_row_type_and_id_decide_even_if_generated_keys_disagree() {
  use eukhe_ai::model_catalog::{flatten_chat_model_catalog, parse_model_groups};

  let groups = parse_model_groups(
    r#"{
    "group": {
      "image:wrong": {"type":"chat","id":"actual","name":"First","api":"openai-responses","provider":"openai","baseUrl":"","input":["text"],"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0},"reasoning":false,"contextWindow":10,"maxTokens":5},
      "chat:absent": {"id":"absent","name":"Missing type","api":"openai-responses","provider":"openai","baseUrl":"","input":["text"],"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0},"reasoning":false,"contextWindow":10,"maxTokens":5},
      "chat:incomplete": {"type":"chat"},
      "chat:other": {"type":"classifier","id":"other"}
    }
  }"#,
  );
  let chat = flatten_chat_model_catalog("openai", &groups);
  assert_eq!(
    chat.keys().map(String::as_str).collect::<Vec<_>>(),
    ["actual"]
  );
  assert_eq!(chat["actual"].name.as_ref(), "First");
}
