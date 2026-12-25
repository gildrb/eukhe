use std::sync::Arc;

use eukhe_types::ai::Model;
use serde::Serialize;
use serde_json::Value;

use super::producer::UpdateProducer;
use super::types::AcpSessionUpdate;

/// One selectable value (ACP `SessionConfigSelectOption`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SessionConfigSelectOption {
  pub value: String,
  pub name: String,
}

/// One session configuration option (ACP `SessionConfigOption`, the
/// select form the product serves).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SessionConfigOption {
  pub id: String,
  pub name: String,
  #[serde(rename = "type")]
  pub kind: &'static str,
  pub category: String,
  #[serde(rename = "currentValue")]
  pub current_value: String,
  pub options: Vec<SessionConfigSelectOption>,
}

/// The current model as the pickers present it (the TS `state.model`):
/// identity plus the coarse `reasoning` flag (the no-registry-entry
/// ladder's only capability signal on the agent-model shape, which
/// carries no thinking-level map). The daemon-attached transport parses
/// the same shape off the `get_connection_state` wire.
#[derive(Debug, Clone, PartialEq)]
pub struct PickerModel {
  pub id: String,
  pub name: String,
  pub provider: String,
  pub reasoning: bool,
}

impl PickerModel {
  pub fn from_model(model: &Model) -> PickerModel {
    PickerModel {
      id: model.id.to_string(),
      name: model.name.to_string(),
      provider: model.provider.clone(),
      reasoning: model.reasoning,
    }
  }

  /// Parse the `get_connection_state` `model` metadata (the daemon
  /// engine's `{ id, name, provider, reasoning }`).
  pub fn from_connection_state(value: &Value) -> Option<PickerModel> {
    Some(PickerModel {
      id: value.get("id")?.as_str()?.to_string(),
      name: value
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string(),
      provider: value.get("provider")?.as_str()?.to_string(),
      reasoning: value
        .get("reasoning")
        .and_then(Value::as_bool)
        .unwrap_or(false),
    })
  }
}

/// The opaque model value the picker hands to clients: the serialized
/// `[provider, model-id]` pair (TS `modelValue`).
pub fn model_value(provider: &str, model_id: &str) -> String {
  serde_json::json!([provider, model_id]).to_string()
}

/// Build the session's configuration options (TS `sessionConfigOptions`):
/// a `model` select over the discovered models (the current model always
/// selectable), plus a `thought_level` select when the model has
/// selectable levels (#2858's map-driven capability — see the gate below).
/// No model resolves to no options, exactly like the TS builder.
pub fn session_config_options(
  model: Option<PickerModel>,
  thinking_level: &str,
  available_levels: &[String],
  models: &[Model],
) -> Vec<SessionConfigOption> {
  let Some(model) = model else {
    return Vec::new();
  };
  let mut available: Vec<(String, PickerModel)> = Vec::new();
  let upsert = |available: &mut Vec<(String, PickerModel)>, value: String, entry: PickerModel| {
    if let Some(slot) = available.iter_mut().find(|(key, _)| *key == value) {
      slot.1 = entry;
    } else {
      available.push((value, entry));
    }
  };
  for candidate in models {
    let value = model_value(&candidate.provider, &candidate.id);
    upsert(&mut available, value, PickerModel::from_model(candidate));
  }
  upsert(
    &mut available,
    model_value(&model.provider, &model.id),
    model.clone(),
  );
  let mut options = vec![SessionConfigOption {
    id: "model".to_string(),
    name: "Model".to_string(),
    kind: "select",
    category: "model".to_string(),
    current_value: model_value(&model.provider, &model.id),
    options: available
      .iter()
      .map(|(value, model)| SessionConfigSelectOption {
        value: value.clone(),
        name: format!("{} ({})", model.name, model.provider),
      })
      .collect(),
  }];
  if available_levels.iter().any(|level| level != "off") {
    options.push(SessionConfigOption {
      id: "thought_level".to_string(),
      name: "Reasoning effort".to_string(),
      kind: "select",
      category: "thought_level".to_string(),
      current_value: thinking_level.to_string(),
      options: available_levels
        .iter()
        .map(|level| SessionConfigSelectOption {
          value: level.clone(),
          name: level.clone(),
        })
        .collect(),
    });
  }
  options
}

/// Serialize the options for a response payload (`configOptions`).
pub fn config_options_value(options: &[SessionConfigOption]) -> Value {
  serde_json::json!({ "configOptions": options })
}

/// Publish the options as a `config_option_update` when they actually
/// changed (TS `refreshConfig`'s JSON-compare gate), stamping the new
/// set as the published state either way. Connection-scoped: the update
/// rides origin turn 0, exactly like the TS publish call.
pub async fn publish_config_options(
  producer: &Arc<UpdateProducer>,
  published: &tokio::sync::Mutex<Vec<SessionConfigOption>>,
  options: Vec<SessionConfigOption>,
) {
  let mut published = published.lock().await;
  if *published == options {
    return;
  }
  (*published).clone_from(&options);
  drop(published);
  let update = AcpSessionUpdate::ConfigOptionUpdate {
    config_options: options,
  };
  let _ = producer
    .publish(&update, 0, super::meta::EukheEventPhase::Event, None)
    .await;
}

#[cfg(test)]
#[path = "config_options_tests.rs"]
mod tests;
