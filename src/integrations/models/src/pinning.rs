use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock};

use crate::schema::{parse_model_catalog, InvalidEntries, ModelCatalogError};
use crate::Model;

type TemplateHeaders = Option<BTreeMap<String, String>>;
type TransportIndex = HashMap<String, HashMap<String, HashMap<String, TemplateHeaders>>>;
type ExactIndex = HashMap<String, HashMap<Arc<str>, BTreeMap<String, String>>>;

#[derive(Clone)]
pub struct PinnedTemplates {
  transports: Arc<TransportIndex>,
  exact: Arc<ExactIndex>,
}

impl Default for PinnedTemplates {
  fn default() -> Self {
    Self {
      transports: Arc::new(HashMap::new()),
      exact: Arc::new(HashMap::new()),
    }
  }
}

impl PinnedTemplates {
  #[must_use]
  pub fn from_compiled() -> Self {
    static COMPILED: LazyLock<PinnedTemplates> = LazyLock::new(PinnedTemplates::build_compiled);
    COMPILED.clone()
  }

  fn build_compiled() -> Self {
    let (mut transports, exact) = Self::index(crate::transports::compiled_models());
    for (provider, api, base_url) in crate::transports::SUPPLEMENTAL_TRANSPORTS {
      transports
        .entry(provider.to_owned())
        .or_default()
        .entry(api.to_owned())
        .or_default()
        .entry(base_url.to_owned())
        .or_insert(None);
    }
    Self::from_indexes(transports, exact)
  }

  pub fn from_models<I: IntoIterator<Item = Model>>(models: I) -> Self {
    let models: Vec<Model> = models.into_iter().collect();
    let (transports, exact) = Self::index(&models);
    Self::from_indexes(transports, exact)
  }

  fn from_indexes(transports: TransportIndex, exact: ExactIndex) -> Self {
    Self {
      transports: Arc::new(transports),
      exact: Arc::new(exact),
    }
  }

  fn index<'a>(models: impl IntoIterator<Item = &'a Model>) -> (TransportIndex, ExactIndex) {
    let mut transports = TransportIndex::new();
    let mut exact = ExactIndex::new();
    for model in models {
      transports
        .entry(model.provider.clone())
        .or_default()
        .entry(model.api.as_str().to_owned())
        .or_default()
        .insert(model.base_url.clone(), model.headers.clone());
      if let Some(headers) = &model.headers {
        exact
          .entry(model.provider.clone())
          .or_default()
          .insert(Arc::clone(&model.id), headers.clone());
      } else if let Some(entries) = exact.get_mut(&model.provider) {
        entries.remove(&model.id);
      }
    }
    (transports, exact)
  }
}

#[derive(Debug, thiserror::Error)]
#[error("Catalog has no models supported by this client")]
pub struct NoSupportedModels;

#[derive(Debug, thiserror::Error)]
pub enum ProviderCatalogError {
  #[error(transparent)]
  Catalog(#[from] ModelCatalogError),
  #[error(transparent)]
  NoSupportedModels(#[from] NoSupportedModels),
}

/// # Errors
pub fn parse_provider_model_catalog(
  payload: &serde_json::Value,
  templates: &PinnedTemplates,
) -> Result<Vec<Model>, ProviderCatalogError> {
  let catalog = parse_model_catalog(payload, InvalidEntries::SkipInvalid)?;
  Ok(pin_catalog_models(catalog.models, templates)?)
}

/// # Errors
pub fn pin_catalog_models(
  mut catalog_models: Vec<Model>,
  templates: &PinnedTemplates,
) -> Result<Vec<Model>, NoSupportedModels> {
  catalog_models.retain_mut(|model| {
    let Some(transport) = templates
      .transports
      .get(model.provider.as_str())
      .and_then(|apis| apis.get(model.api.as_str()))
      .and_then(|base_urls| base_urls.get(model.base_url.as_str()))
    else {
      return false;
    };
    let exact = templates
      .exact
      .get(model.provider.as_str())
      .and_then(|models| models.get(model.id.as_ref()));
    model.headers = exact.or(transport.as_ref()).cloned();
    true
  });
  if catalog_models.is_empty() {
    return Err(NoSupportedModels);
  }
  Ok(catalog_models)
}

#[cfg(test)]
#[path = "pinning_tests.rs"]
mod tests;
