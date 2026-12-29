use std::path::Path;

use eukhe_bend::rules::undo::Fix;

use super::store::{Blob, Store};
use super::{existing, Entry, UndoError};

const SYMLINK_MODE: &str = "120000";
const EXECUTABLE_MODE: &str = "100755";

pub(super) async fn apply(
  store: &Store,
  entries: Vec<Entry>,
  fixes: &[Fix],
) -> Result<Vec<String>, UndoError> {
  if entries.len() != fixes.len() {
    return Err(UndoError::Answer(
      format!("{} fixes for {} paths", fixes.len(), entries.len()),
      "/undo",
    ));
  }
  let workspace = store.workspace();
  for (entry, fix) in entries.iter().zip(fixes) {
    if *fix == Fix::Remove {
      remove(workspace, &entry.path)?;
    }
  }
  let mut restored = Vec::new();
  for (entry, fix) in entries.into_iter().zip(fixes) {
    match fix {
      Fix::Keep => continue,
      Fix::Remove => {}
      Fix::Write => {
        let Some(blob) = entry.before else {
          return Err(::core::convert::Into::into({
            UndoError::Answer(
              format!("a write of {} the snapshot does not have", entry.path),
              "/undo",
            )
          }));
        };
        write(store, workspace, &entry.path, &blob).await?;
      }
    }
    restored.push(entry.path);
  }
  Ok(restored)
}

fn remove(workspace: &Path, path: &str) -> Result<(), UndoError> {
  let full = workspace.join(path);
  existing(std::fs::remove_file(&full))?;
  let mut dir = full.parent();
  while let Some(parent) =
    dir.filter(|parent| *parent != workspace && parent.starts_with(workspace))
  {
    if std::fs::remove_dir(parent).is_err() {
      break;
    }
    dir = parent.parent();
  }
  Ok(())
}

async fn write(store: &Store, workspace: &Path, path: &str, blob: &Blob) -> Result<(), UndoError> {
  let full = workspace.join(path);
  if let Some(parent) = full.parent() {
    std::fs::create_dir_all(parent)?;
  }
  let content = store.blob(&blob.oid).await?;
  if let Some(meta) = existing(std::fs::symlink_metadata(&full))? {
    if meta.is_dir() {
      std::fs::remove_dir(&full)?;
    } else {
      std::fs::remove_file(&full)?;
    }
  }
  if blob.mode == SYMLINK_MODE {
    let target = String::from_utf8_lossy(&content);
    std::os::unix::fs::symlink(&*target, &full)?;
    return Ok(());
  }
  std::fs::write(&full, &content)?;
  let mode = if blob.mode == EXECUTABLE_MODE {
    0o755
  } else {
    0o644
  };
  std::fs::set_permissions(&full, std::os::unix::fs::PermissionsExt::from_mode(mode))?;
  Ok(())
}
