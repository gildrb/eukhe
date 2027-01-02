use eukhe_ai::models::get_supported_thinking_levels;
use eukhe_ai::providers::all::get_builtin_model;
use eukhe_types::pi_ai::{Model, ModelThinkingLevel};
use serde_json::{json, Value};

fn model(provider: &str, id: &str) -> Model {
  get_builtin_model(provider, id).unwrap_or_else(|| panic!("{provider}/{id} is defined"))
}

fn levels(model: &Model) -> Vec<&'static str> {
  get_supported_thinking_levels(model)
    .into_iter()
    .map(ModelThinkingLevel::as_str)
    .collect()
}

#[test]
fn astra_efforts_match_the_published_controls_for_both_logins() {
  let snapshot: Value = serde_json::from_str(include_str!("../../models/catalog/models-dev.json"))
    .expect("models.dev snapshot");
  let id = "gpt-6.3-astra";
  let efforts = snapshot["openai"]["models"][id]["reasoning_options"]
    .as_array()
    .expect("reasoning controls")
    .iter()
    .find(|option| option["type"] == "effort")
    .expect("effort control");
  for provider in ["openai", "openai-codex"] {
    assert_eq!(json!(levels(&model(provider, id))), efforts["values"]);
  }
}
