use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::schema::{parse_model_catalog, InvalidEntries, ModelCatalogError};
use crate::Model;

type TemplateHeaders = Option<BTreeMap<String, String>>;

#[derive(Clone, Default)]
pub struct PinnedTemplates {
  transports: HashMap<String, HashMap<String, HashMap<String, TemplateHeaders>>>,
  exact: HashMap<String, HashMap<Arc<str>, BTreeMap<String, String>>>,
}

impl PinnedTemplates {
  #[must_use]
  pub fn from_compiled() -> Self {
    let compiled = Self::index(crate::transports::compiled_models());
    crate::transports::SUPPLEMENTAL_TRANSPORTS.into_iter().fold(
      compiled,
      |mut pinned, (provider, api, base_url)| {
        pinned
          .transports
          .entry(provider.to_owned())
          .or_default()
          .entry(api.to_owned())
          .or_default()
          .entry(base_url.to_owned())
          .or_insert(None);
        pinned
      },
    )
  }

  pub fn from_models<I: IntoIterator<Item = Model>>(models: I) -> Self {
    let models: Vec<Model> = models.into_iter().collect();
    Self::index(&models)
  }

  fn index<'a>(models: impl IntoIterator<Item = &'a Model>) -> Self {
    models
      .into_iter()
      .fold(Self::default(), |mut pinned, model| {
        pinned
          .transports
          .entry(model.provider.clone())
          .or_default()
          .entry(model.api.as_str().to_owned())
          .or_default()
          .insert(model.base_url.clone(), model.headers.clone());
        if let Some(headers) = &model.headers {
          pinned
            .exact
            .entry(model.provider.clone())
            .or_default()
            .insert(Arc::clone(&model.id), headers.clone());
        } else if let Some(entries) = pinned.exact.get_mut(&model.provider) {
          entries.remove(&model.id);
        }
        pinned
      })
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
