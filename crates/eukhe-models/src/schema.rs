use std::collections::HashSet;
use std::sync::Arc;

use serde::Deserialize;

use eukhe_types::ai::{Api, Model, ModelCompat, ModelCost, ModelInput, ThinkingLevelMap};
use eukhe_types::JsNumber;

use crate::compat::is_model_compat;

const MAX_MODEL_CATALOG_MODELS: usize = 20_000;

/// Parsed model catalog (`ModelCatalogV1` in the TS reference).
#[derive(Debug, Clone)]
pub struct ModelCatalogV1 {
  pub schema_version: u64,
  pub models: Vec<Model>,
}

/// How an invalid entry is handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidEntries {
  /// Lenient parse: drop bad entries, keep the rest.
  SkipInvalid,
  /// Bundled/strict loads: one bad entry rejects the payload.
  Reject,
}

/// The strict catalog entry schema (`deny_unknown_fields` — TS
/// `strictObject`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CatalogModelSchema {
  id: Arc<str>,
  name: Arc<str>,
  api: String,
  provider: String,
  #[serde(rename = "baseUrl")]
  base_url: String,
  reasoning: bool,
  #[serde(default)]
  thinking_level_map: Option<ThinkingLevelMap>,
  input: Vec<ModelInput>,
  cost: CatalogCost,
  #[serde(rename = "contextWindow")]
  context_window: u64,
  #[serde(rename = "maxTokens")]
  max_tokens: u64,
  #[serde(default)]
  featured: Option<bool>,
  #[serde(default)]
  compat: Option<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogCost {
  input: JsNumber,
  output: JsNumber,
  cache_read: JsNumber,
  cache_write: JsNumber,
}

/// Why a catalog payload is rejected.
#[derive(Debug, thiserror::Error)]
pub enum ModelCatalogError {
  /// The payload is not an object, or its `schemaVersion` is not `1`.
  #[error("Unsupported model catalog schema version")]
  UnsupportedSchemaVersion,
  /// `models` is missing, not a list, empty, or over the size limit.
  #[error("Invalid model catalog model count")]
  InvalidModelCount,
  /// The envelope or an entry fails the strict schema.
  #[error("Invalid model catalog entry")]
  InvalidEntry(#[source] EntryDefect),
  /// Two entries share a `(provider, id)` pair.
  #[error("Duplicate model catalog entry [\"{provider}\",\"{id}\"]")]
  DuplicateEntry { provider: String, id: Arc<str> },
  /// No entry survives validation.
  #[error("Model catalog has no compatible entries")]
  NoCompatibleEntries,
}

/// What is wrong with one catalog entry (or the envelope around them).
#[derive(Debug, thiserror::Error)]
pub enum EntryDefect {
  /// The value does not deserialize into the strict shape.
  #[error("it does not match the schema: {0}")]
  Schema(#[from] serde_json::Error),
  /// A text field is shorter or longer than its bounds.
  #[error("{field} is out of its length bounds")]
  FieldLength { field: &'static str },
  /// A text field carries a control character.
  #[error("{field} carries a control character")]
  ControlCharacter { field: &'static str },
  /// `input` lists no modality or more than two.
  #[error("input lists {count} modalities")]
  InputCount { count: usize },
  /// A cost is not finite or out of `0..=1_000_000`.
  #[error("a cost is out of range")]
  CostOutOfRange,
  /// `contextWindow` or `maxTokens` is out of `1..=100_000_000`.
  #[error("contextWindow or maxTokens is out of range")]
  TokenLimitOutOfRange,
  /// The `compat` block does not fit the entry's `api`.
  #[error("the compat block does not fit api {api}")]
  Compat { api: String },
}

/// Parse a catalog payload against the strict schema.
///
/// # Errors
///
/// Fails on an unsupported `schemaVersion` or payload shape, a `models`
/// list that is empty or over the size limit, an invalid entry under
/// [`InvalidEntries::Reject`], duplicate `(provider, id)` pairs, or when
/// no entry survives validation.
pub fn parse_model_catalog(
  value: &serde_json::Value,
  policy: InvalidEntries,
) -> Result<ModelCatalogV1, ModelCatalogError> {
  if value
    .get("schemaVersion")
    .and_then(serde_json::Value::as_u64)
    != Some(1)
  {
    return Err(ModelCatalogError::UnsupportedSchemaVersion);
  }
  let Some(models) = value
    .get("models")
    .and_then(serde_json::Value::as_array)
    .filter(|models| (1..=MAX_MODEL_CATALOG_MODELS).contains(&models.len()))
  else {
    return Err(ModelCatalogError::InvalidModelCount);
  };
  let mut parsed: Vec<Model> = Vec::with_capacity(models.len());
  let mut seen: HashSet<(&str, &str)> = HashSet::new();
  for candidate in models {
    let model = match parse_entry(candidate) {
      Ok(model) => model,
      Err(defect) if policy == InvalidEntries::SkipInvalid => {
        tracing::debug!(%defect, "skipping invalid model catalog entry");
        continue;
      }
      Err(defect) => return Err(ModelCatalogError::InvalidEntry(defect)),
    };
    let text = |key: &str| {
      candidate
        .get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
    };
    let key = (text("provider"), text("id"));
    if !seen.insert(key) {
      return Err(ModelCatalogError::DuplicateEntry {
        provider: model.provider,
        id: model.id,
      });
    }
    parsed.push(model);
  }
  if parsed.is_empty() {
    return Err(ModelCatalogError::NoCompatibleEntries);
  }
  Ok(ModelCatalogV1 {
    schema_version: 1,
    models: parsed,
  })
}

fn parse_entry(candidate: &serde_json::Value) -> Result<Model, EntryDefect> {
  let entry = CatalogModelSchema::deserialize(candidate)?;
  validate_entry(&entry)?;
  if !is_model_compat(&entry.api, entry.compat.as_ref()) {
    return Err(EntryDefect::Compat { api: entry.api });
  }
  Ok(Model {
    id: entry.id,
    name: entry.name,
    api: Api::parse(&entry.api),
    provider: entry.provider,
    base_url: entry.base_url,
    reasoning: entry.reasoning,
    thinking_level_map: entry.thinking_level_map,
    input: entry.input,
    cost: ModelCost {
      input: entry.cost.input,
      output: entry.cost.output,
      cache_read: entry.cost.cache_read,
      cache_write: entry.cost.cache_write,
    },
    context_window: entry.context_window,
    max_tokens: entry.max_tokens,
    max_tokens_explicit: false,
    featured: entry.featured,
    headers: None,
    compat: entry.compat.map(|raw| ModelCompat { raw }),
    int: None,
    tps: None,
  })
}

fn validate_entry(entry: &CatalogModelSchema) -> Result<(), EntryDefect> {
  for (field, value) in [("id", &entry.id), ("name", &entry.name)] {
    bounded(field, value, 1, 1_024)?;
    if value.chars().any(char::is_control) {
      return Err(EntryDefect::ControlCharacter { field });
    }
  }
  for (field, value) in [("api", &entry.api), ("provider", &entry.provider)] {
    bounded(field, value, 1, 128)?;
  }
  bounded("baseUrl", &entry.base_url, 0, 2_048)?;
  if entry.input.is_empty() || entry.input.len() > 2 {
    return Err(EntryDefect::InputCount {
      count: entry.input.len(),
    });
  }
  for cost in [
    entry.cost.input,
    entry.cost.output,
    entry.cost.cache_read,
    entry.cost.cache_write,
  ] {
    let value = cost.as_f64();
    if !(0.0..=1_000_000.0).contains(&value) {
      return Err(EntryDefect::CostOutOfRange);
    }
  }
  if !(1..=100_000_000).contains(&entry.context_window)
    || !(1..=100_000_000).contains(&entry.max_tokens)
  {
    return Err(EntryDefect::TokenLimitOutOfRange);
  }
  for value in entry
    .thinking_level_map
    .iter()
    .flat_map(|map| map.values())
    .flatten()
  {
    bounded("thinkingLevelMap", value, 1, 128)?;
  }
  Ok(())
}

fn bounded(field: &'static str, value: &str, min: usize, max: usize) -> Result<(), EntryDefect> {
  let length = value.chars().count();
  if length < min || length > max {
    return Err(EntryDefect::FieldLength { field });
  }
  Ok(())
}

#[cfg(test)]
#[path = "schema_tests.rs"]
mod tests;
