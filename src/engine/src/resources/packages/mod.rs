mod git;
mod manager;
mod npm;
mod process;
pub(crate) mod resolve;
pub mod resource_config;
mod source;
mod update;

#[cfg(test)]
mod tests;

pub use manager::{
  BundledSkillsDir, ConfiguredPackage, PackageManager, PackageManagerOptions, PackageUpdate,
  ProgressAction, ProgressEvent, ProgressEventKind, UserOrProject,
};
pub use resolve::{
  MetadataSource, MissingPackage, PathMetadata, ResolvedPaths, ResolvedResource, ResourceOrigin,
  ResourceType,
};
pub use source::{
  parse_git_url, GitSource, LocalSource, NpmSource, ParsedSource, SourceDefect, SourceParseError,
  SourcePart, SourceScope,
};

use std::fmt::Write as _;
use std::path::PathBuf;

pub use crate::resources::settings::CONFIG_DIR_NAME;

pub(crate) use npm::NETWORK_TIMEOUT_MS;

pub(crate) fn is_offline_mode_enabled() -> bool {
  std::env::var("EUKHE_OFFLINE").is_ok_and(|value| {
    value == "1" || value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("yes")
  })
}

pub(crate) fn package_dir() -> PathBuf {
  if let Ok(env_dir) = std::env::var("EUKHE_PACKAGE_DIR") {
    if !env_dir.is_empty() {
      return expand_tilde(&env_dir);
    }
  }
  std::env::current_exe()
    .ok()
    .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
    .unwrap_or_else(|| PathBuf::from("."))
}

#[must_use]
pub fn docs_path() -> PathBuf {
  package_dir().join("docs")
}

pub(crate) fn home_path(mut home: PathBuf, rest: &str) -> PathBuf {
  if !rest.is_empty() {
    home.push(rest.strip_prefix('/').unwrap_or(rest));
  }
  home
}

fn expand_tilde(path: &str) -> PathBuf {
  if path == "~" {
    return home_dir();
  }
  if let Some(rest) = path.strip_prefix("~/") {
    return home_dir().join(rest);
  }
  PathBuf::from(path)
}

fn home_dir() -> PathBuf {
  eukhe_platform::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

pub(crate) fn source_checkout_root() -> Option<&'static std::path::Path> {
  static ROOT: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(|| {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
      .ancestors()
      .nth(2)?;
    checkout_containing(root, &std::env::current_exe().ok()?)
  });
  ROOT.as_deref()
}

fn checkout_containing(root: &std::path::Path, exe: &std::path::Path) -> Option<PathBuf> {
  let root = std::fs::canonicalize(root).ok()?;
  std::fs::canonicalize(exe)
    .ok()?
    .starts_with(&root)
    .then_some(root)
}

pub(crate) fn get_bundled_skills_dir() -> PathBuf {
  let packaged = package_dir().join("skills");
  if packaged.is_dir() {
    return packaged;
  }
  if let Some(root) = source_checkout_root() {
    let source_checkout = root.join("skills");
    if source_checkout.is_dir() {
      return source_checkout;
    }
  }
  packaged
}

pub(crate) fn temporary_root() -> PathBuf {
  std::env::temp_dir().join("pi-extensions")
}

pub(crate) fn temporary_dir(prefix: &str, suffix: Option<&str>) -> PathBuf {
  use sha2::{Digest, Sha256};

  let mut hasher = Sha256::new();
  hasher.update(format!("{prefix}-{}", suffix.unwrap_or_default()).as_bytes());
  let digest = hasher.finalize();
  let hash: String = digest[..4].iter().fold(String::new(), |mut output, byte| {
    let _ = write!(output, "{byte:02x}");
    output
  });
  temporary_root()
    .join(prefix)
    .join(&hash)
    .join(suffix.unwrap_or_default())
}

#[cfg(test)]
pub(crate) mod test_support {
  pub(crate) static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());
}
