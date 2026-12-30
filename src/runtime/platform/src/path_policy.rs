use std::path::{Path, PathBuf};

use eukhe_types::path_policy::{resolve_with, OwnRule, PathPolicy, PathRule, RealPath};

#[must_use]
pub fn resolve(absolute: &Path) -> RealPath {
  resolve_with(absolute, |next| {
    std::fs::symlink_metadata(next)
      .ok()
      .filter(|metadata| metadata.file_type().is_symlink())
      .and_then(|_| std::fs::read_link(next).ok())
  })
}

#[must_use]
pub fn real_path(absolute: &Path) -> PathBuf {
  resolve(absolute).into_path()
}

#[must_use]
pub fn resolve_policy(
  roots: Vec<PathBuf>,
  protected: Vec<PathRule>,
  secret: Vec<PathBuf>,
  own: Vec<OwnRule>,
) -> PathPolicy {
  PathPolicy::resolve_with(roots, protected, secret, own, resolve)
}

#[cfg(test)]
mod tests;
