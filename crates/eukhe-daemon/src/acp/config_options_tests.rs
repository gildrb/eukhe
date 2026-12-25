use super::*;
use eukhe_types::pi_ai::Api;
use serde_json::json;

fn model(provider: &str, id: &str, name: &str, reasoning: bool) -> Model {
  Model {
    id: id.into(),
    name: name.into(),
    api: Api::parse("faux"),
    provider: provider.to_string(),
    base_url: "http://localhost:0".to_string(),
    reasoning,
    thinking_level_map: None,
    input: vec![eukhe_types::ai::ModelInput::Text],
    cost: eukhe_types::ai::ModelCost {
      input: eukhe_types::JsNumber::from(0.0),
      output: eukhe_types::JsNumber::from(0.0),
      cache_read: eukhe_types::JsNumber::from(0.0),
      cache_write: eukhe_types::JsNumber::from(0.0),
    },
    context_window: 128_000,
    max_tokens: 4_096,
    max_tokens_explicit: false,
    featured: None,
    headers: None,
    compat: None,
    int: None,
    tps: None,
  }
}

fn levels(names: &[&str]) -> Vec<String> {
  names.iter().map(std::string::ToString::to_string).collect()
}

#[test]
fn model_value_is_the_serialized_pair() {
  // JSON.stringify shape, byte-identical: `["provider","model"]`.
  assert_eq!(model_value("faux", "faux-1"), r#"["faux","faux-1"]"#);
}

#[test]
fn no_model_yields_no_options() {
  assert_eq!(
    session_config_options(None, "medium", &levels(&["off"]), &[]).len(),
    0
  );
}

/// #2858's map-driven capability: the effort picker follows the
/// model's addressable levels, not the coarse `reasoning` flag — a
/// `reasoning: false` model whose map addresses levels serves the
/// picker, and a list without a non-`off` entry (the `["off"]`-only
/// or empty shape) hides it.
#[test]
fn the_effort_picker_follows_the_map_driven_capability() {
  let flagged_false = PickerModel::from_model(&model("faux", "map-model", "Map Model", false));
  let mapped = levels(&["minimal", "low", "medium", "high", "xhigh"]);
  let options = session_config_options(Some(flagged_false.clone()), "high", &mapped, &[]);
  assert_eq!(
    options.len(),
    2,
    "the addressable map serves the picker: {options:?}"
  );
  assert_eq!(options[1].id, "thought_level");
  assert_eq!(options[1].options.len(), 5, "{options:?}");
  // A model with no selectable surface (`off` only) hides the
  // picker even when the list is non-empty.
  let off_only = session_config_options(Some(flagged_false.clone()), "off", &levels(&["off"]), &[]);
  assert_eq!(off_only.len(), 1, "no surface, no picker: {off_only:?}");
  // An empty levels list hides it too.
  let none = session_config_options(Some(flagged_false), "off", &[], &[]);
  assert_eq!(none.len(), 1, "no levels, no picker: {none:?}");
}

#[test]
fn model_option_lists_discovered_and_current_models() {
  let current = PickerModel::from_model(&model("faux", "faux-1", "Faux Model", true));
  let models = vec![
    model("faux", "plain", "Plain", false),
    model("other", "m2", "M Two", false),
  ];
  let options = session_config_options(
    Some(current),
    "medium",
    &levels(&["off", "medium", "high"]),
    &models,
  );
  assert_eq!(options.len(), 2);
  let model_option = &options[0];
  assert_eq!(model_option.id, "model");
  assert_eq!(model_option.kind, "select");
  assert_eq!(model_option.category, "model");
  assert_eq!(model_option.current_value, model_value("faux", "faux-1"));
  // Discovery order, the current model appended when undiscovered.
  let values: Vec<&str> = model_option
    .options
    .iter()
    .map(|option| option.value.as_str())
    .collect();
  assert_eq!(
    values,
    vec![
      model_value("faux", "plain").as_str(),
      model_value("other", "m2").as_str(),
      model_value("faux", "faux-1").as_str(),
    ]
  );
  assert_eq!(model_option.options[0].name, "Plain (faux)");
  // The effort option follows the current model's levels.
  let effort = &options[1];
  assert_eq!(effort.id, "thought_level");
  assert_eq!(effort.name, "Reasoning effort");
  assert_eq!(effort.category, "thought_level");
  assert_eq!(effort.current_value, "medium");
  assert_eq!(
    effort
      .options
      .iter()
      .map(|o| o.value.as_str())
      .collect::<Vec<_>>(),
    vec!["off", "medium", "high"]
  );
}

#[test]
fn duplicate_values_collapse_and_the_current_model_wins_its_slot() {
  let current = PickerModel::from_model(&model("faux", "shared", "Live Name", false));
  // A discovered model with the same (provider, id): the current
  // model replaces the discovered entry in place (TS `Map.set`).
  let models = vec![model("faux", "shared", "Discovered Name", false)];
  let options = session_config_options(Some(current), "off", &levels(&["off"]), &models);
  assert_eq!(options[0].options.len(), 1);
  assert_eq!(options[0].options[0].name, "Live Name (faux)");
  // Non-reasoning current model: no effort option.
  assert_eq!(options.len(), 1);
}

#[test]
fn connection_state_metadata_parses() {
  let parsed = PickerModel::from_connection_state(&json!({
      "id": "faux-1", "name": "Faux Model", "provider": "faux", "reasoning": true
  }))
  .expect("metadata parses");
  assert_eq!(parsed.id, "faux-1");
  assert!(parsed.reasoning);
  assert!(PickerModel::from_connection_state(&json!({ "id": "x" })).is_none());
}

#[test]
fn response_value_carries_config_options() {
  let current = PickerModel::from_model(&model("faux", "faux-1", "Faux Model", false));
  let options = session_config_options(Some(current), "off", &[], &[]);
  let value = config_options_value(&options);
  assert_eq!(value["configOptions"][0]["id"], "model");
  assert_eq!(
    value["configOptions"][0]["currentValue"],
    r#"["faux","faux-1"]"#
  );
}
