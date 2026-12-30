use std::path::{Path, PathBuf};

use anyhow::anyhow;

use super::toolchain::expand_home;

fn executable_dir() -> PathBuf {
  std::env::current_exe()
    .ok()
    .and_then(|exe| exe.parent().map(Path::to_path_buf))
    .unwrap_or_else(|| PathBuf::from("."))
}

fn runtime_candidate_dirs() -> Vec<PathBuf> {
  let explicit = std::env::var("EUKHE_PACKAGE_DIR")
    .ok()
    .filter(|dir| !dir.is_empty())
    .map(|dir| expand_home(&dir));
  let explicit_root = explicit.is_some();
  let package = explicit.unwrap_or_else(executable_dir);
  let mut candidates = Vec::with_capacity(if explicit_root { 4 } else { 3 });
  candidates.push(package.join("rlm"));
  if explicit_root {
    candidates.push(package.join("src/runtime/kernel"));
  }
  candidates.push(package.join("dist/rlm"));
  candidates.extend(
    crate::resources::packages::source_checkout_root()
      .filter(|root| !explicit_root || *root != package.as_path())
      .map(|root| root.join("src/runtime/kernel")),
  );
  candidates
}

/// # Errors
pub fn resolve_runtime_source_dir() -> anyhow::Result<PathBuf> {
  select_runtime_source_dir(&runtime_candidate_dirs())
}

fn select_runtime_source_dir(candidates: &[PathBuf]) -> anyhow::Result<PathBuf> {
  if let Some(found) = candidates
    .iter()
    .find(|candidate| candidate.join("pyproject.toml").exists())
  {
    return Ok(found.clone());
  }
  let looked = candidates
    .iter()
    .map(|candidate| candidate.display().to_string())
    .collect::<Vec<_>>()
    .join(", ");
  Err(anyhow!(
    "the rlm kernel runtime directory was not found (looked in: {looked}); \
         reinstall eukhe so rlm/ ships beside the binary, or set EUKHE_PACKAGE_DIR \
         to the directory that contains it"
  ))
}

#[cfg(test)]
#[path = "runtime_source_tests.rs"]
mod tests;
