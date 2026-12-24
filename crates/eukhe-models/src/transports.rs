use std::collections::HashSet;
use std::sync::LazyLock;

use eukhe_ai::models_generated::MODELS;

use crate::metrics;
use crate::pi_ai_model::registry_model;
use crate::Model;

/// # Panics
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

pub const SUPPLEMENTAL_TRANSPORTS: [(&str, &str, &str); 1] =
  [("azure-openai-responses", "azure-openai-responses", "")];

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
mod tests {
  use super::*;

  #[test]
  fn the_compiled_catalog_converts_every_pi_ai_entry() {
    let pi_ai_entries: usize = MODELS.values().map(|catalog| catalog.len()).sum();
    assert_eq!(compiled_models().len(), pi_ai_entries);
  }

  #[test]
  fn the_supplement_only_adds_missing_transports() {
    let compiled: HashSet<(&str, &str, &str)> = compiled_models()
      .iter()
      .map(|model| {
        (
          model.provider.as_str(),
          model.api.as_str(),
          model.base_url.as_str(),
        )
      })
      .collect();
    for tuple in SUPPLEMENTAL_TRANSPORTS {
      assert!(!compiled.contains(&tuple), "{tuple:?} is compiled already");
    }
    let tuples = compiled_transport_tuples();
    let providers = compiled_provider_ids();
    for tuple in SUPPLEMENTAL_TRANSPORTS {
      assert!(tuples.contains(&tuple), "{tuple:?}");
      assert!(providers.contains(tuple.0), "{tuple:?}");
    }
  }
}
