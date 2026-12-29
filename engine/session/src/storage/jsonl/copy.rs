use std::future::Future;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use eukhe_types::access::{PRIVATE_DIR_MODE, PRIVATE_FILE_MODE};

use super::snapshot::FileStamp;
use super::storage::MAIN_FILE;

const COPY_ATTEMPTS: usize = 8;

#[derive(Debug, thiserror::Error)]
pub enum CopyError {
  #[error("{action} {}: {source}", path.display())]
  Io {
    action: &'static str,
    path: PathBuf,
    #[source]
    source: io::Error,
  },
  #[error("source {} kept committing through {attempts} copy attempts", path.display())]
  SourceBusy { path: PathBuf, attempts: usize },
}

/// Copies session storage into a new staging directory.
///
/// # Errors
///
/// Returns [`CopyError::Io`] if a filesystem operation fails or
/// [`CopyError::SourceBusy`] if the commit log changes on every attempt.
pub fn copy_jsonl_storage<'a>(
  source: &'a Path,
  target: &'a Path,
) -> impl Future<Output = Result<(), CopyError>> + Send + 'a {
  let main = source.join(MAIN_FILE);
  async move {
    for _ in 0..COPY_ATTEMPTS {
      let published = copy_without_main(source, target, &main).await?;
      match finish_copy(&main, target, published).await? {
        Snapshot::Consistent => return Ok(()),
        Snapshot::Torn => tokio::fs::remove_dir_all(target)
          .await
          .map_err(io("remove torn copy", target))?,
      }
    }
    Err(CopyError::SourceBusy {
      path: source.to_owned(),
      attempts: COPY_ATTEMPTS,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Snapshot {
  Consistent,
  Torn,
}

async fn published_marker(path: &Path) -> Result<FileStamp, CopyError> {
  let metadata = tokio::fs::metadata(path)
    .await
    .map_err(io("inspect", path))?;
  Ok(FileStamp::from(&metadata))
}

async fn copy_without_main(
  source: &Path,
  target: &Path,
  main: &Path,
) -> Result<FileStamp, CopyError> {
  tokio::fs::DirBuilder::new()
    .mode(PRIVATE_DIR_MODE)
    .create(target)
    .await
    .map_err(io("create staging directory", target))?;
  let published = published_marker(main).await?;
  let mut pending = vec![(source.to_owned(), target.to_owned())];
  while let Some((from, to)) = pending.pop() {
    let mut entries = tokio::fs::read_dir(&from)
      .await
      .map_err(io("read directory", &from))?;
    while let Some(entry) = entries
      .next_entry()
      .await
      .map_err(io("read directory", &from))?
    {
      let name = entry.file_name();
      if from == source && name == MAIN_FILE {
        continue;
      }
      let path = entry.path();
      let destination = to.join(name);
      let file_type = entry.file_type().await.map_err(io("inspect", &path))?;
      if file_type.is_dir() {
        tokio::fs::DirBuilder::new()
          .mode(PRIVATE_DIR_MODE)
          .create(&destination)
          .await
          .map_err(io("create", &destination))?;
        pending.push((path, destination));
      } else {
        copy_file(&path, &destination).await?;
      }
    }
  }
  Ok(published)
}

async fn copy_file(path: &Path, destination: &Path) -> Result<u64, CopyError> {
  let copied = tokio::fs::copy(path, destination)
    .await
    .map_err(io("copy", path))?;
  tokio::fs::set_permissions(
    destination,
    std::fs::Permissions::from_mode(PRIVATE_FILE_MODE),
  )
  .await
  .map_err(io("restrict", destination))?;
  Ok(copied)
}

async fn finish_copy(
  main: &Path,
  target: &Path,
  published: FileStamp,
) -> Result<Snapshot, CopyError> {
  let copied = copy_file(main, &target.join(MAIN_FILE)).await?;
  Ok(
    if copied == published.len && published_marker(main).await? == published {
      Snapshot::Consistent
    } else {
      Snapshot::Torn
    },
  )
}

fn io<'a>(action: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> CopyError + 'a {
  move |source| CopyError::Io {
    action,
    path: path.to_owned(),
    source,
  }
}

#[cfg(test)]
#[path = "copy_tests.rs"]
mod tests;
