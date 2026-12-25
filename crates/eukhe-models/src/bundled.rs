use std::path::{Path, PathBuf};

use crate::pinning::{pin_catalog_models, NoSupportedModels, PinnedTemplates};
use crate::schema::{parse_model_catalog, InvalidEntries, ModelCatalogError};
use crate::Model;

/// The packaged models asset file name.
pub const PACKAGED_MODEL_CATALOG_FILE: &str = "models.bundled.json";

/// Location of the bundled catalog assets.
#[derive(Debug, Clone)]
pub struct BundledAssets {
  dir: PathBuf,
}

impl BundledAssets {
  /// The package directory: `EUKHE_PACKAGE_DIR` when set (the wire-internal
  /// identifier, kept for TS parity), else the executable's directory.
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

  /// Assets at the package root ([`BundledAssets::package_dir`]).
  #[must_use]
  pub fn at_package_root() -> Self {
    Self {
      dir: Self::package_dir(),
    }
  }

  /// Assets at an explicit directory (tests, staged installs).
  pub fn from_dir(dir: impl Into<PathBuf>) -> Self {
    Self { dir: dir.into() }
  }

  /// The directory the assets are read from.
  #[must_use]
  pub fn dir(&self) -> &Path {
    &self.dir
  }

  /// The path of the bundled models snapshot.
  #[must_use]
  pub fn models_path(&self) -> PathBuf {
    self.dir.join(PACKAGED_MODEL_CATALOG_FILE)
  }

  /// Raw text of the bundled models snapshot. `Ok(None)`: the install has
  /// no snapshot, and the compiled catalog serves.
  ///
  /// # Errors
  ///
  /// Fails when the file is there but cannot be read.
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

/// Why the install's bundled models snapshot is not used.
#[derive(Debug, thiserror::Error)]
pub enum BundledModelsDefect {
  /// The file is there, but it cannot be read.
  #[error("it cannot be read: {0}")]
  Unreadable(#[source] std::io::Error),
  /// The file is not valid JSON.
  #[error("it is not valid JSON: {0}")]
  InvalidJson(#[source] serde_json::Error),
  /// The file does not match the model catalog schema.
  #[error("it is not a valid model catalog: {0}")]
  InvalidCatalog(#[source] ModelCatalogError),
  /// No entry of the file pins to a transport of this client.
  #[error("its models do not pin to a transport of this client: {0}")]
  Unpinnable(#[source] NoSupportedModels),
}

/// The compiled catalog serves in place of a damaged bundled snapshot.
/// This is the reason, for the user to see.
#[derive(Debug, thiserror::Error)]
#[error(
    "the bundled model catalog {} is not used, because {defect}; the compiled catalog serves in its place",
    path.display()
)]
pub struct BundledCatalogFallback {
  /// The path of the damaged snapshot.
  pub path: PathBuf,
  /// What is wrong with the snapshot.
  #[source]
  pub defect: BundledModelsDefect,
}

/// Load and pin the bundled models snapshot. The same steps as TS
/// `loadBundledModels`.
///
/// # Errors
///
/// Fails when the asset is not valid JSON, does not match the catalog
/// schema, or has no entry that pins to a compiled transport.
pub fn load_bundled_models(
  asset: &str,
  templates: &PinnedTemplates,
) -> Result<Vec<Model>, BundledModelsDefect> {
  let payload: serde_json::Value =
    serde_json::from_str(asset).map_err(BundledModelsDefect::InvalidJson)?;
  let catalog = parse_model_catalog(&payload, InvalidEntries::Reject)
    .map_err(BundledModelsDefect::InvalidCatalog)?;
  pin_catalog_models(catalog.models, templates).map_err(BundledModelsDefect::Unpinnable)
}

#[cfg(test)]
#[path = "bundled_tests.rs"]
mod tests;
