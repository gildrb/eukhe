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
    let Ok(Some(models)) = self.resolution() else {
      return transports::compiled_models();
    };
    models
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
#[path = "chain_tests.rs"]
mod tests;
