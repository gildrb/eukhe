use std::path::{Path, PathBuf};

use crate::pinning::{pin_catalog_models, NoSupportedModels, PinnedTemplates};
use crate::schema::{
  parse_model_catalog_source, CatalogSourceError, InvalidEntries, ModelCatalogError,
};
use crate::Model;

pub const PACKAGED_MODEL_CATALOG_FILE: &str = "models.bundled.json";

#[derive(Debug, Clone)]
pub struct BundledAssets {
  dir: PathBuf,
}

impl BundledAssets {
  pub fn package_dir() -> PathBuf {
    std::env::var_os("EUKHE_PACKAGE_DIR")
      .filter(|value| !value.is_empty())
      .map_or_else(
        || {
          std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .unwrap_or_default()
        },
        PathBuf::from,
      )
  }

  #[must_use]
  pub fn at_package_root() -> Self {
    Self {
      dir: Self::package_dir(),
    }
  }

  pub fn from_dir(dir: impl Into<PathBuf>) -> Self {
    Self { dir: dir.into() }
  }

  #[must_use]
  pub fn dir(&self) -> &Path {
    &self.dir
  }

  #[must_use]
  pub fn models_path(&self) -> PathBuf {
    self.dir.join(PACKAGED_MODEL_CATALOG_FILE)
  }

  /// # Errors
  pub fn read_models(&self) -> std::io::Result<Option<String>> {
    std::fs::read_to_string(self.models_path()).map_or_else(
      |error| {
        if error.kind() == std::io::ErrorKind::NotFound {
          Ok(None)
        } else {
          Err(error)
        }
      },
      |text| Ok(Some(text)),
    )
  }
}

#[derive(Debug, thiserror::Error)]
pub enum BundledModelsDefect {
  #[error("it cannot be read: {0}")]
  Unreadable(#[source] std::io::Error),
  #[error("it is not valid JSON: {0}")]
  InvalidJson(#[source] serde_json::Error),
  #[error("it is not a valid model catalog: {0}")]
  InvalidCatalog(#[source] ModelCatalogError),
  #[error("its models do not pin to a transport of this client: {0}")]
  Unpinnable(#[source] NoSupportedModels),
}

#[derive(Debug, thiserror::Error)]
#[error(
    "the bundled model catalog {} is not used, because {defect}; the compiled catalog serves in its place",
    path.display()
)]
pub struct BundledCatalogFallback {
  pub path: PathBuf,
  #[source]
  pub defect: BundledModelsDefect,
}

/// # Errors
pub fn load_bundled_models(
  asset: &str,
  templates: &PinnedTemplates,
) -> Result<Vec<Model>, BundledModelsDefect> {
  let catalog =
    parse_model_catalog_source(asset, InvalidEntries::Reject).map_err(|error| match error {
      CatalogSourceError::InvalidJson(error) => BundledModelsDefect::InvalidJson(error),
      CatalogSourceError::Catalog(error) => BundledModelsDefect::InvalidCatalog(error),
    })?;
  pin_catalog_models(catalog.models, templates).map_err(BundledModelsDefect::Unpinnable)
}

#[cfg(test)]
#[path = "bundled_tests.rs"]
mod tests;
