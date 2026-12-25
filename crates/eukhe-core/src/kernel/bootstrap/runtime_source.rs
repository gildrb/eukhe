use std::path::{Path, PathBuf};

use anyhow::anyhow;

use super::toolchain::expand_home;

fn package_dir() -> PathBuf {
  if let Ok(env_dir) = std::env::var("EUKHE_PACKAGE_DIR") {
    if !env_dir.is_empty() {
      return expand_home(&env_dir);
    }
  }
  let exe_dir = std::env::current_exe()
    .ok()
    .and_then(|exe| exe.parent().map(Path::to_path_buf))
    .unwrap_or_else(|| PathBuf::from("."));
  exe_dir
}

fn runtime_candidate_dirs() -> Vec<PathBuf> {
  let package = package_dir();
  let mut candidates = vec![package.join("rlm"), package.join("dist").join("rlm")];
  candidates.extend(crate::packages::source_checkout_root().map(|root| root.join("rlm")));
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
