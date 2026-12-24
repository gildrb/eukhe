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
  match std::fs::symlink_metadata(&old) {
    Ok(meta) if meta.is_dir() => {}
    Ok(_) => return Ok(()),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
    Err(error) => return Err(error),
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
mod tests {
  use super::*;

  #[test]
  fn session_snapshots_lie_in_the_work_root() {
    assert_eq!(
      session_snapshots_dir(
        Path::new("/home/u/.eukhe"),
        Path::new("/home/u/.eukhe/sessions/019a")
      ),
      Some(PathBuf::from("/home/u/.eukhe-work/kernels/019a"))
    );
  }

  #[test]
  fn storage_snapshots_move_to_the_work_root() {
    let dir = tempfile::tempdir().unwrap();
    let agent_dir = dir.path().join("agent");
    let storage = agent_dir.join("sessions/019a");
    let old = storage.join("kernels/conv-1");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(snapshot_path_in(&old), "dill").unwrap();
    std::fs::write(manifest_path_in(&old), "{}").unwrap();
    std::fs::write(storage.join("main.jsonl"), "{}\n").unwrap();
    move_storage_snapshots(&agent_dir, &storage).unwrap();
    move_storage_snapshots(&agent_dir, &storage).unwrap();
    let new = session_snapshots_dir(&agent_dir, &storage)
      .unwrap()
      .join("conv-1");
    let read = |path: PathBuf| std::fs::read_to_string(path).ok();
    assert_eq!(
      (
        read(snapshot_path_in(&new)),
        read(manifest_path_in(&new)),
        storage.join("kernels").exists(),
        read(storage.join("main.jsonl")),
        new.starts_with(dir.path().join("agent-work")),
      ),
      (
        Some("dill".to_owned()),
        Some("{}".to_owned()),
        false,
        Some("{}\n".to_owned()),
        true,
      )
    );
  }

  #[test]
  fn paths_match_ts_layout() {
    assert_eq!(
      snapshot_path_in("/tmp/art"),
      PathBuf::from("/tmp/art/kernel-state.dill")
    );
    assert_eq!(
      manifest_path_in("/tmp/art"),
      PathBuf::from("/tmp/art/kernel-state.json")
    );
  }
}
