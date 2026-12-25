use std::collections::HashSet;
use std::sync::LazyLock;

use eukhe_ai::models_generated::MODELS;

use crate::metrics;
use crate::pi_ai_model::registry_model;
use crate::Model;

/// The compiled catalog, shared as one immutable list (the TS
/// `installedModels`): every built-in provider's pi-ai models in provider
/// order, in the registry's model form.
///
/// # Panics
///
/// Panics when a compiled pi-ai entry has no registry form (a compat
/// block that is not a JSON object); the compiled table is static data
/// and this crate's tests convert every entry.
#[must_use]
pub fn compiled_models() -> &'static [Model] {
  static COMPILED: LazyLock<Vec<Model>> = LazyLock::new(|| {
    let mut models: Vec<Model> = MODELS
      .values()
      .flat_map(|catalog| catalog.values())
      .map(|model| {
        registry_model(model)
          .unwrap_or_else(|error| panic!("the compiled pi-ai catalog converts: {error}"))
      })
      .collect();
    metrics::attach_all(&mut models);
    models.shrink_to_fit();
    models
  });
  &COMPILED
}

/// The transports the client implements that the pi-ai compiled catalog
/// carries no entry for: the `(provider, api, baseUrl)` tuples the bundled
/// model catalog (`models.bundled.json`) selects outside pi-ai's own
/// provider tables. Template-less (no request headers): pinning keeps the
/// catalog's entries on these transports, and the catalog still cannot
/// introduce any other.
pub const SUPPLEMENTAL_TRANSPORTS: [(&str, &str, &str); 1] =
  [("azure-openai-responses", "azure-openai-responses", "")];

/// Distinct compiled `(provider, api, baseUrl)` tuples: the compiled
/// catalog's, then [`SUPPLEMENTAL_TRANSPORTS`].
#[must_use]
pub fn compiled_transport_tuples() -> Vec<(&'static str, &'static str, &'static str)> {
  let mut seen: HashSet<(&str, &str, &str)> = HashSet::new();
  compiled_models()
    .iter()
    .map(|model| {
      (
        model.provider.as_str(),
        model.api.as_str(),
        model.base_url.as_str(),
      )
    })
    .chain(SUPPLEMENTAL_TRANSPORTS)
    .filter(|tuple| seen.insert(*tuple))
    .collect()
}

/// The provider ids the client compiles in: every compiled catalog
/// provider and the supplemental transports' providers.
#[must_use]
pub fn compiled_provider_ids() -> std::collections::BTreeSet<&'static str> {
  compiled_models()
    .iter()
    .map(|model| model.provider.as_str())
    .chain(
      SUPPLEMENTAL_TRANSPORTS
        .iter()
        .map(|(provider, _, _)| *provider),
    )
    .collect()
}

#[cfg(test)]
#[path = "transports_tests.rs"]
mod tests;
