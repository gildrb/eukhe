use std::collections::BTreeMap;
use std::sync::Arc;

use eukhe_types::ai::{ModelCompat, ModelCost};
use eukhe_types::pi_ai;

use crate::Model;

/// Why a pi-ai model has no registry form.
#[derive(Debug, thiserror::Error)]
pub enum ConversionError {
  /// The compatibility block serialized to a JSON value other than an
  /// object.
  #[error("the compat block of {model} has no registry form: expected an object, got {value}")]
  CompatNotAnObject {
    model: String,
    value: serde_json::Value,
  },
  /// The compatibility block did not serialize.
  #[error("the compat block of {model} has no registry form: {source}")]
  CompatUnserializable {
    model: String,
    #[source]
    source: serde_json::Error,
  },
}

/// The registry form of one pi-ai catalog model.
///
/// # Errors
///
/// Fails when the compatibility block does not serialize to a JSON object
/// (the registry keeps it as the raw map).
pub fn registry_model(model: &pi_ai::Model) -> Result<Model, ConversionError> {
  Ok(Model {
    id: Arc::clone(&model.id),
    name: Arc::clone(&model.name),
    api: model.api.clone(),
    provider: model.provider.as_str().to_owned(),
    base_url: model.base_url.clone(),
    reasoning: model.reasoning,
    thinking_level_map: model.thinking_level_map.as_ref().map(|map| {
      map
        .iter()
        .map(|(&level, value)| (level, value.clone()))
        .collect()
    }),
    input: model.input.clone(),
    cost: ModelCost {
      input: model.cost.input.into(),
      output: model.cost.output.into(),
      cache_read: model.cost.cache_read.into(),
      cache_write: model.cost.cache_write.into(),
    },
    context_window: model.context_window,
    max_tokens: model.max_tokens,
    max_tokens_explicit: false,
    featured: model.featured,
    headers: model.headers.as_ref().map(|headers| {
      headers
        .iter()
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect::<BTreeMap<_, _>>()
    }),
    compat: model
      .compat
      .as_ref()
      .map(|compat| registry_compat(&model.id, compat))
      .transpose()?,
    int: None,
    tps: None,
  })
}

/// The registry keeps the compat block as its raw JSON map (both forms
/// share the TS wire shape).
fn registry_compat(id: &str, compat: &pi_ai::ModelCompat) -> Result<ModelCompat, ConversionError> {
  match serde_json::to_value(compat) {
    Ok(serde_json::Value::Object(raw)) => Ok(ModelCompat { raw }),
    Ok(value) => Err(ConversionError::CompatNotAnObject {
      model: id.to_string(),
      value,
    }),
    Err(source) => Err(ConversionError::CompatUnserializable {
      model: id.to_string(),
      source,
    }),
  }
}

#[cfg(test)]
#[path = "pi_ai_model_tests.rs"]
mod tests;
