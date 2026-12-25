use std::collections::{BTreeMap, HashMap};

use crate::schema::{parse_model_catalog, InvalidEntries, ModelCatalogError};
use crate::Model;

/// A template's request headers.
type TemplateHeaders = Option<BTreeMap<String, String>>;

/// The compiled `(provider, api, baseUrl)` template tables for pinning.
#[derive(Clone, Default)]
pub struct PinnedTemplates {
  /// `(provider, api, baseUrl)` -> transport template headers.
  transports: HashMap<String, HashMap<String, HashMap<String, TemplateHeaders>>>,
  /// `(provider, id)` -> exact model template headers.
  exact: HashMap<String, HashMap<String, TemplateHeaders>>,
}

impl PinnedTemplates {
  /// Index the compiled catalog plus the header-less
  /// [`SUPPLEMENTAL_TRANSPORTS`](crate::transports::SUPPLEMENTAL_TRANSPORTS)
  /// (production use).
  #[must_use]
  pub fn from_compiled() -> Self {
    let compiled = Self::index(crate::transports::compiled_models());
    crate::transports::SUPPLEMENTAL_TRANSPORTS.into_iter().fold(
      compiled,
      |mut pinned, (provider, api, base_url)| {
        // A supplemental tuple never replaces a compiled one.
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

  /// Index an arbitrary template list (tests).
  pub fn from_models<I: IntoIterator<Item = Model>>(models: I) -> Self {
    let models: Vec<Model> = models.into_iter().collect();
    Self::index(&models)
  }

  /// The tables of `models`, in order: a later model with the same
  /// `(provider, api, baseUrl)` or `(provider, id)` replaces an earlier one.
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
        pinned
          .exact
          .entry(model.provider.clone())
          .or_default()
          .insert(model.id.to_string(), model.headers.clone());
        pinned
      })
  }
}

/// No catalog entry pins to a compiled transport: the catalog carried
/// nothing this client supports.
#[derive(Debug, thiserror::Error)]
#[error("Catalog has no models supported by this client")]
pub struct NoSupportedModels;

/// Why a provider catalog payload yields no models.
#[derive(Debug, thiserror::Error)]
pub enum ProviderCatalogError {
  /// The payload fails schema parsing.
  #[error(transparent)]
  Catalog(#[from] ModelCatalogError),
  /// No entry pins to a compiled transport.
  #[error(transparent)]
  NoSupportedModels(#[from] NoSupportedModels),
}

/// Catalog data can select installed transports, but cannot change where
/// credentials are sent: parse the payload with skip-invalid semantics and
/// keep only entries whose `(provider, api, baseUrl)` matches a compiled
/// tuple. `Err` means the catalog carried nothing this client supports.
///
/// # Errors
///
/// Fails when the payload fails schema parsing (unsupported schema version,
/// invalid model count, duplicates) or when no entry pins to a compiled
/// transport.
pub fn parse_provider_model_catalog(
  payload: &serde_json::Value,
  templates: &PinnedTemplates,
) -> Result<Vec<Model>, ProviderCatalogError> {
  let catalog = parse_model_catalog(payload, InvalidEntries::SkipInvalid)?;
  Ok(pin_catalog_models(catalog.models, templates)?)
}

/// Pin an already-parsed catalog's models to compiled transports.
///
/// # Errors
///
/// Fails when no entry pins to a compiled transport: the catalog carried
/// nothing this client supports.
pub fn pin_catalog_models(
  catalog_models: Vec<Model>,
  templates: &PinnedTemplates,
) -> Result<Vec<Model>, NoSupportedModels> {
  let mut models = Vec::with_capacity(catalog_models.len());
  for model in catalog_models {
    let Some(transport) = templates
      .transports
      .get(model.provider.as_str())
      .and_then(|apis| apis.get(model.api.as_str()))
      .and_then(|base_urls| base_urls.get(model.base_url.as_str()))
    else {
      // Non-matching tuples drop silently: the catalog can never
      // introduce a transport.
      continue;
    };
    let exact = templates
      .exact
      .get(model.provider.as_str())
      .and_then(|models| models.get(model.id.as_ref()));
    let mut pinned = model;
    pinned.headers = exact.and_then(Clone::clone).or_else(|| transport.clone());
    models.push(pinned);
  }
  if models.is_empty() {
    return Err(NoSupportedModels);
  }
  Ok(models)
}

#[cfg(test)]
#[path = "pinning_tests.rs"]
mod tests;
