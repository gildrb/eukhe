use std::path::PathBuf;
use std::sync::OnceLock;

use crate::bundled::{
  load_bundled_models, BundledAssets, BundledCatalogFallback, BundledModelsDefect,
};
use crate::effective::effective_catalog;
use crate::pinning::PinnedTemplates;
use crate::transports;
use crate::Model;

pub struct ModelCatalog {
  bundled: BundledAssets,
  resolved: OnceLock<Resolution>,
}

type Resolution = Result<Option<Vec<Model>>, BundledCatalogFallback>;

impl Default for ModelCatalog {
  fn default() -> Self {
    Self::new()
  }
}

impl ModelCatalog {
  #[must_use]
  pub fn new() -> Self {
    Self::from_assets(BundledAssets::at_package_root())
  }

  #[must_use]
  pub fn with_bundled_dir(bundled_dir: PathBuf) -> Self {
    Self::from_assets(BundledAssets::from_dir(bundled_dir))
  }

  fn from_assets(bundled: BundledAssets) -> Self {
    Self {
      bundled,
      resolved: OnceLock::new(),
    }
  }

  pub fn models(&self) -> &[Model] {
    match self.resolution() {
      Ok(Some(models)) => models,
      Ok(None) | Err(_) => transports::compiled_models(),
    }
  }

  #[must_use]
  pub fn bundled_fallback(&self) -> Option<&BundledCatalogFallback> {
    self.resolution().as_ref().err()
  }

  fn resolution(&self) -> &Resolution {
    self.resolved.get_or_init(|| {
      let loaded = match self.bundled.read_models() {
        Ok(None) => return Ok(None),
        Ok(Some(asset)) => load_bundled_models(&asset, &PinnedTemplates::from_compiled()),
        Err(error) => Err(BundledModelsDefect::Unreadable(error)),
      };
      loaded
        .map(|bundled| {
          let mut models = effective_catalog(bundled, transports::compiled_models());
          crate::metrics::attach_all(&mut models);
          Some(models)
        })
        .map_err(|defect| {
          let fallback = BundledCatalogFallback {
            path: self.bundled.models_path(),
            defect,
          };
          tracing::warn!("{fallback}");
          fallback
        })
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use eukhe_types::JsNumber;
  use serde_json::json;

  fn catalog_model<'a>(models: &'a [Model], provider: &str, id: &str) -> &'a Model {
    models
      .iter()
      .find(|model| model.provider == provider && model.id.as_ref() == id)
      .unwrap_or_else(|| panic!("{provider}/{id} in the catalog"))
  }

  fn models_json(ids: &[&str]) -> String {
    let compiled = transports::compiled_models();
    let anthropic = compiled
      .iter()
      .find(|m| m.provider == "anthropic")
      .expect("compiled anthropic");
    let models: Vec<serde_json::Value> = ids
      .iter()
      .map(|id| {
        json!({
            "id": id,
            "name": id,
            "api": anthropic.api,
            "provider": anthropic.provider,
            "baseUrl": anthropic.base_url,
            "reasoning": false,
            "input": ["text"],
            "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0},
            "contextWindow": 128_000,
            "maxTokens": 4_096,
        })
      })
      .collect();
    serde_json::to_string(&json!({"schemaVersion": 1, "models": models})).unwrap()
  }

  #[test]
  fn compiled_catalog_without_a_bundled_asset() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = ModelCatalog::with_bundled_dir(dir.path().into());
    assert_eq!(catalog.models(), transports::compiled_models());
    let haiku = catalog_model(catalog.models(), "anthropic", "claude-haiku-5-5");
    assert_eq!(
      (haiku.int, haiku.tps),
      (Some(JsNumber(36.5)), Some(JsNumber(254.2)))
    );
  }

  #[test]
  fn a_bundled_asset_adds_to_the_compiled_catalog() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
      dir.path().join("models.bundled.json"),
      models_json(&["bundled-a"]),
    )
    .unwrap();
    let catalog = ModelCatalog::with_bundled_dir(dir.path().into());
    let models = catalog.models();
    assert_eq!(models[0].id.as_ref(), "bundled-a");
    assert_eq!(&models[1..], transports::compiled_models());
  }

  #[test]
  fn a_bundle_without_a_compiled_model_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
      dir.path().join("models.bundled.json"),
      include_str!("../tests/fixtures/catalog.v1.json"),
    )
    .unwrap();
    let catalog = ModelCatalog::with_bundled_dir(dir.path().into());
    let haiku = catalog_model(catalog.models(), "anthropic", "claude-haiku-5-5");
    assert_eq!(
      haiku,
      catalog_model(
        transports::compiled_models(),
        "anthropic",
        "claude-haiku-5-5"
      )
    );
    assert_eq!(
      (haiku.int, haiku.tps),
      (Some(JsNumber(36.5)), Some(JsNumber(254.2)))
    );
    let fable = catalog_model(catalog.models(), "anthropic", "claude-fable-5-2");
    assert_eq!(
      (fable.int, fable.tps),
      (Some(JsNumber(64.8)), Some(JsNumber(108.3)))
    );
  }

  #[test]
  fn a_bundled_duplicate_gets_the_catalog_metrics() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
      dir.path().join("models.bundled.json"),
      models_json(&["claude-haiku-5-5"]),
    )
    .unwrap();
    let catalog = ModelCatalog::with_bundled_dir(dir.path().into());
    let haiku = catalog_model(catalog.models(), "anthropic", "claude-haiku-5-5");
    assert_eq!(
      (haiku.int, haiku.tps),
      (Some(JsNumber(36.5)), Some(JsNumber(254.2)))
    );
  }

  #[test]
  fn damaged_bundled_asset_serves_the_compiled_catalog_and_keeps_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("models.bundled.json");
    std::fs::write(&path, "{broken").unwrap();
    let json_error = serde_json::from_str::<serde_json::Value>("{broken").unwrap_err();
    let catalog = ModelCatalog::with_bundled_dir(dir.path().into());
    assert_eq!(catalog.models(), transports::compiled_models());
    assert_eq!(
      catalog.bundled_fallback().map(ToString::to_string),
      Some(
        BundledCatalogFallback {
          path,
          defect: BundledModelsDefect::InvalidJson(json_error),
        }
        .to_string()
      )
    );
  }

  #[test]
  fn a_missing_bundled_asset_has_no_fallback_reason() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = ModelCatalog::with_bundled_dir(dir.path().into());
    assert_eq!(catalog.models(), transports::compiled_models());
    assert!(catalog.bundled_fallback().is_none());
  }

  #[test]
  fn a_usable_bundled_asset_has_no_fallback_reason() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
      dir.path().join("models.bundled.json"),
      models_json(&["bundled-a"]),
    )
    .unwrap();
    let catalog = ModelCatalog::with_bundled_dir(dir.path().into());
    assert!(catalog.bundled_fallback().is_none());
  }
}
