use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use eukhe_bend::rules::undo::Fix;

use super::store::{Blob, Content, Store, SYMLINK_MODE};
use super::{existing, Entry, UndoError};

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
  let writes = entries
    .iter()
    .zip(fixes)
    .filter_map(|(entry, fix)| match fix {
      Fix::Write => Some(entry),
      Fix::Keep | Fix::Remove => None,
    })
    .map(|entry| {
      let blob = entry.before.as_ref().ok_or_else(|| {
        UndoError::Answer(
          format!("a write of {} the snapshot does not have", entry.path),
          "/undo",
        )
      })?;
      let full = workspace.join(&entry.path);
      if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent)?;
      }
      Ok((full, blob))
    });
  store.read_blobs(writes, write).await?;
  Ok(
    entries
      .into_iter()
      .zip(fixes)
      .filter(|(_, fix)| **fix != Fix::Keep)
      .map(|(entry, _)| entry.path)
      .collect(),
  )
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

fn write(full: &Path, blob: &Blob, content: Content<'_>) -> Result<(), UndoError> {
  if let Some(meta) = existing(std::fs::symlink_metadata(full))? {
    if meta.is_dir() {
      std::fs::remove_dir(full)?;
    } else if matches!(content, Content::Bytes(_)) {
      std::fs::remove_file(full)?;
    }
  }
  match content {
    Content::Bytes(bytes) if blob.mode == SYMLINK_MODE => {
      std::os::unix::fs::symlink(OsStr::from_bytes(bytes), full)?;
      return Ok(());
    }
    Content::Bytes(bytes) => std::fs::write(full, bytes)?,
    Content::Spilled(temp) => temp.persist(full).map_err(|error| error.error)?,
  }
  let mode = if blob.mode == EXECUTABLE_MODE {
    0o755
  } else {
    0o644
  };
  std::fs::set_permissions(full, std::os::unix::fs::PermissionsExt::from_mode(mode))?;
  Ok(())
}
