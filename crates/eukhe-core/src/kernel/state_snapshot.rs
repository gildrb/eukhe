use std::path::{Path, PathBuf};

pub const DEFAULT_SNAPSHOT_MAX_BYTES: u64 = 256 * 1024 * 1024;
pub const DEFAULT_SNAPSHOT_MAX_VARIABLE_BYTES: u64 = 16 * 1024 * 1024;

const KERNEL_STATE_BASENAME: &str = "kernel-state";

const KERNELS_DIR: &str = "kernels";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotSkip {
  pub name: String,
  pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnapshotResult {
  pub saved: Vec<String>,
  pub skipped: Vec<SnapshotSkip>,
  pub pruned: Option<Vec<String>>,
  pub bytes: u64,
  pub path: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreResult {
  pub restored: Vec<String>,
  pub failed: Vec<SnapshotSkip>,
  pub path: PathBuf,
}

pub fn snapshot_path_in(artifact_dir: impl AsRef<Path>) -> PathBuf {
  artifact_dir
    .as_ref()
    .join(format!("{KERNEL_STATE_BASENAME}.dill"))
}

pub fn manifest_path_in(artifact_dir: impl AsRef<Path>) -> PathBuf {
  artifact_dir
    .as_ref()
    .join(format!("{KERNEL_STATE_BASENAME}.json"))
}

#[must_use]
pub fn session_snapshots_dir(agent_dir: &Path, storage_dir: &Path) -> Option<PathBuf> {
  let work_root = eukhe_types::platform::dirs::work_root_of(agent_dir)?;
  Some(work_root.join(KERNELS_DIR).join(storage_dir.file_name()?))
}

/// # Errors
pub fn move_storage_snapshots(agent_dir: &Path, storage_dir: &Path) -> std::io::Result<()> {
  let old = storage_dir.join(KERNELS_DIR);
  if !crate::platform::fs::missing(std::fs::symlink_metadata(&old))?
    .is_some_and(|meta| meta.is_dir())
  {
    return Ok(());
  }
  let Some(new) = session_snapshots_dir(agent_dir, storage_dir) else {
    return Ok(());
  };
  if let Some(parent) = new.parent() {
    crate::platform::perms::create_dir_all_private(parent)?;
  }
  crate::platform::move_dir(&old, &new)
}

#[cfg(test)]
#[path = "state_snapshot_tests.rs"]
mod tests;
