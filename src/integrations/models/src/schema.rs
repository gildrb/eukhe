use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::de::IgnoredAny;
use serde::Deserialize;
use serde_json::value::RawValue;

use eukhe_types::ai::{Api, Model, ModelCompat, ModelCost, ModelInput, ThinkingLevelMap};
use eukhe_types::JsNumber;

use crate::compat::is_model_compat;

const MAX_MODEL_CATALOG_MODELS: usize = 20_000;

#[derive(Debug, Clone)]
pub struct ModelCatalogV1 {
  pub schema_version: u64,
  pub models: Vec<Model>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidEntries {
  SkipInvalid,
  Reject,
}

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

#[derive(Debug, thiserror::Error)]
pub enum ModelCatalogError {
  #[error("Unsupported model catalog schema version")]
  UnsupportedSchemaVersion,
  #[error("Invalid model catalog model count")]
  InvalidModelCount,
  #[error("Invalid model catalog entry")]
  InvalidEntry(#[source] EntryDefect),
  #[error("Duplicate model catalog entry [\"{provider}\",\"{id}\"]")]
  DuplicateEntry { provider: String, id: Arc<str> },
  #[error("Model catalog has no compatible entries")]
  NoCompatibleEntries,
}

#[derive(Debug)]
pub(crate) enum CatalogSourceError {
  InvalidJson(serde_json::Error),
  Catalog(ModelCatalogError),
}

#[derive(Debug, thiserror::Error)]
pub enum EntryDefect {
  #[error("it does not match the schema: {0}")]
  Schema(#[from] serde_json::Error),
  #[error("{field} is out of its length bounds")]
  FieldLength { field: &'static str },
  #[error("{field} carries a control character")]
  ControlCharacter { field: &'static str },
  #[error("input lists {count} modalities")]
  InputCount { count: usize },
  #[error("a cost is out of range")]
  CostOutOfRange,
  #[error("contextWindow or maxTokens is out of range")]
  TokenLimitOutOfRange,
  #[error("the compat block does not fit api {api}")]
  Compat { api: String },
}

/// # Errors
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
  collect_models(models.len(), policy, models.iter().map(parse_entry))
}

pub(crate) fn parse_model_catalog_source(
  source: &str,
  policy: InvalidEntries,
) -> Result<ModelCatalogV1, CatalogSourceError> {
  let document: HashMap<String, &RawValue> =
    serde_json::from_str(source).map_err(|error| top_level_error(source, error))?;
  let version = document
    .get("schemaVersion")
    .copied()
    .and_then(|raw| serde_json::from_str::<u64>(raw.get()).ok());
  if version != Some(1) {
    return Err(CatalogSourceError::Catalog(
      ModelCatalogError::UnsupportedSchemaVersion,
    ));
  }
  let Some(models_raw) = document.get("models").copied() else {
    return Err(CatalogSourceError::Catalog(
      ModelCatalogError::InvalidModelCount,
    ));
  };
  let models: Vec<&RawValue> = serde_json::from_str(models_raw.get())
    .map_err(|_| CatalogSourceError::Catalog(ModelCatalogError::InvalidModelCount))?;
  if !(1..=MAX_MODEL_CATALOG_MODELS).contains(&models.len()) {
    return Err(CatalogSourceError::Catalog(
      ModelCatalogError::InvalidModelCount,
    ));
  }
  collect_models(
    models.len(),
    policy,
    models.iter().map(|candidate| parse_entry_json(candidate)),
  )
  .map_err(CatalogSourceError::Catalog)
}

fn collect_models(
  capacity: usize,
  policy: InvalidEntries,
  entries: impl IntoIterator<Item = Result<Model, EntryDefect>>,
) -> Result<ModelCatalogV1, ModelCatalogError> {
  let mut parsed: Vec<Model> = Vec::with_capacity(capacity);
  let mut seen = HashSet::with_capacity(capacity);
  for entry in entries {
    let model = match entry {
      Ok(model) => model,
      Err(defect) if policy == InvalidEntries::SkipInvalid => {
        tracing::debug!(%defect, "skipping invalid model catalog entry");
        continue;
      }
      Err(defect) => return Err(ModelCatalogError::InvalidEntry(defect)),
    };
    push_entry(&mut parsed, &mut seen, model)?;
  }
  finish_catalog(parsed)
}

fn top_level_error(source: &str, error: serde_json::Error) -> CatalogSourceError {
  if error.classify() != serde_json::error::Category::Data {
    return CatalogSourceError::InvalidJson(error);
  }
  match serde_json::from_str::<IgnoredAny>(source) {
    Ok(_) => CatalogSourceError::Catalog(ModelCatalogError::UnsupportedSchemaVersion),
    Err(syntax) => CatalogSourceError::InvalidJson(syntax),
  }
}

fn push_entry(
  parsed: &mut Vec<Model>,
  seen: &mut HashSet<(String, Arc<str>)>,
  model: Model,
) -> Result<(), ModelCatalogError> {
  let key = (model.provider.clone(), Arc::clone(&model.id));
  if !seen.insert(key) {
    return Err(ModelCatalogError::DuplicateEntry {
      provider: model.provider,
      id: model.id,
    });
  }
  parsed.push(model);
  Ok(())
}

fn finish_catalog(parsed: Vec<Model>) -> Result<ModelCatalogV1, ModelCatalogError> {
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
  finish_entry(entry)
}

fn parse_entry_json(candidate: &RawValue) -> Result<Model, EntryDefect> {
  let entry = serde_json::from_str::<CatalogModelSchema>(candidate.get())?;
  finish_entry(entry)
}

fn finish_entry(entry: CatalogModelSchema) -> Result<Model, EntryDefect> {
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
