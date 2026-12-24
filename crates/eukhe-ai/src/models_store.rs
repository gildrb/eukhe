use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::AnyModel;
use futures::future::BoxFuture;
use serde::{Deserialize, Deserializer, Serialize};

use crate::utils::diagnostics::Thrown;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsStoreEntry {
  #[serde(deserialize_with = "deserialize_known_models")]
  pub models: Vec<AnyModel>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub last_modified: Option<f64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub checked_at: Option<f64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub etag: Option<String>,
}

const KNOWN_MODEL_TYPES: [&str; 3] = ["chat", "image", "classifier"];

fn deserialize_known_models<'de, D: Deserializer<'de>>(
  deserializer: D,
) -> Result<Vec<AnyModel>, D::Error> {
  let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
  values
    .into_iter()
    .filter(|value| {
      value.get("type").is_none_or(|model_type| {
        model_type
          .as_str()
          .is_some_and(|model_type| KNOWN_MODEL_TYPES.contains(&model_type))
      })
    })
    .map(|value| serde_json::from_value(value).map_err(serde::de::Error::custom))
    .collect()
}

#[derive(Debug, Clone, Default)]
pub struct ModelsStoreOperationOptions {
  pub signal: Option<AbortSignal>,
}

pub trait ModelsStore: Send + Sync {
  fn read(
    &self,
    provider_id: &str,
    options: ModelsStoreOperationOptions,
  ) -> BoxFuture<'_, Result<Option<ModelsStoreEntry>, Thrown>>;
  fn write(
    &self,
    provider_id: &str,
    entry: ModelsStoreEntry,
    options: ModelsStoreOperationOptions,
  ) -> BoxFuture<'_, Result<(), Thrown>>;
  fn delete(
    &self,
    provider_id: &str,
    options: ModelsStoreOperationOptions,
  ) -> BoxFuture<'_, Result<(), Thrown>>;
}

#[derive(Debug, Default)]
pub struct InMemoryModelsStore {
  entries: Mutex<HashMap<String, ModelsStoreEntry>>,
}

impl InMemoryModelsStore {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, ModelsStoreEntry>> {
    self.entries.lock().unwrap_or_else(PoisonError::into_inner)
  }
}

fn throw_if_aborted(options: &ModelsStoreOperationOptions) -> Result<(), Thrown> {
  options
    .signal
    .as_ref()
    .map_or(Ok(()), AbortSignal::throw_if_aborted)
}

impl ModelsStore for InMemoryModelsStore {
  fn read(
    &self,
    provider_id: &str,
    options: ModelsStoreOperationOptions,
  ) -> BoxFuture<'_, Result<Option<ModelsStoreEntry>, Thrown>> {
    let result = throw_if_aborted(&options).map(|()| self.entries().get(provider_id).cloned());
    Box::pin(async move { result })
  }

  fn write(
    &self,
    provider_id: &str,
    entry: ModelsStoreEntry,
    options: ModelsStoreOperationOptions,
  ) -> BoxFuture<'_, Result<(), Thrown>> {
    let result = throw_if_aborted(&options).map(|()| {
      self.entries().insert(provider_id.to_owned(), entry);
    });
    Box::pin(async move { result })
  }

  fn delete(
    &self,
    provider_id: &str,
    options: ModelsStoreOperationOptions,
  ) -> BoxFuture<'_, Result<(), Thrown>> {
    let result = throw_if_aborted(&options).map(|()| {
      self.entries().remove(provider_id);
    });
    Box::pin(async move { result })
  }
}
