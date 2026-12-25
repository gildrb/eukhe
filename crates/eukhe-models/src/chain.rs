use std::path::PathBuf;
use std::sync::OnceLock;

use crate::bundled::{
  load_bundled_models, BundledAssets, BundledCatalogFallback, BundledModelsDefect,
};
use crate::effective::effective_catalog;
use crate::pinning::PinnedTemplates;
use crate::transports;
use crate::Model;

/// The built-in model catalog: the union of the bundled snapshot and the
/// compiled catalog.
pub struct ModelCatalog {
  bundled: BundledAssets,
  /// The resolution, computed on first use.
  resolved: OnceLock<Resolution>,
}

/// The union when a bundle is present and valid. Absence and damage
/// both serve the compiled models, but only damage has a diagnostic.
type Resolution = Result<Option<Vec<Model>>, BundledCatalogFallback>;

impl Default for ModelCatalog {
  fn default() -> Self {
    Self::new()
  }
}

impl ModelCatalog {
  /// The production catalog: bundled assets at the package root.
  #[must_use]
  pub fn new() -> Self {
    Self::from_assets(BundledAssets::at_package_root())
  }

  /// [`ModelCatalog::new`] with an explicit bundled-asset directory
  /// (tests, staged installs).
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

  /// The built-in models: the bundled snapshot's union with the compiled
  /// catalog. Never fails; never touches the network.
  pub fn models(&self) -> &[Model] {
    let Ok(Some(models)) = self.resolution() else {
      return transports::compiled_models();
    };
    models
  }

  /// Why the compiled catalog serves in place of the install's bundled
  /// snapshot. `None` when the snapshot is in use or the install has none.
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
