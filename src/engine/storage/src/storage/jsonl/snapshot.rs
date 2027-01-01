use std::ffi::OsString;
use std::fs;
use std::future::Future;
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;
use std::time::SystemTime;

use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, JsonValue};

use super::native::native_env;
use super::storage::{is_sidecar_file_name, JsonlStorage, SnapshotEntries, Target, MAIN_FILE};
use crate::documents::{materialize_document, DocToken};
use crate::env::FileSystem;
use crate::errors::StorageError;
use crate::session::{SessionError, SessionResult};
use crate::storage::MemoryStorage;
use crate::types::{ConversationId, DocumentPoint, EntryRecord, Storage};

const SNAPSHOT_ATTEMPTS: usize = 8;

#[must_use]
pub fn has_regular_marker(dir: &Path) -> bool {
  fs::symlink_metadata(dir.join(MAIN_FILE)).is_ok_and(|metadata| metadata.is_file())
}

/// # Errors
pub fn has_commit_log(dir: &Path) -> io::Result<bool> {
  Ok(commit_log(dir)?.is_some())
}

fn commit_log(dir: &Path) -> io::Result<Option<FileStamp>> {
  let path = dir.join(MAIN_FILE);
  let stamp = match fs::symlink_metadata(&path) {
    Ok(metadata) if metadata.is_file() && metadata.len() > 0 => FileStamp::from(&metadata),
    Ok(_) => return Ok(None),
    Err(error)
      if matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
      ) =>
    {
      return Ok(None);
    }
    Err(error) => return Err(error),
  };
  let file = fs::File::open(path)?;
  let mut bytes = [0; 1024];
  let mut end = stamp.len;
  while end > 0 {
    let count = usize::try_from(end).map_or(bytes.len(), |len| len.min(bytes.len()));
    let start = end - count as u64;
    let chunk = &mut bytes[..count];
    file.read_exact_at(chunk, start)?;
    if chunk.contains(&b'\n') {
      return Ok(Some(stamp));
    }
    end = start;
  }
  Ok(None)
}

pub fn file_times(dir: &Path) -> impl Iterator<Item = SystemTime> {
  fs::read_dir(dir)
    .into_iter()
    .flatten()
    .filter_map(|entry| entry.ok()?.metadata().ok())
    .filter(fs::Metadata::is_file)
    .filter_map(|metadata| metadata.modified().ok())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct FileStamp {
  dev: u64,
  ino: u64,
  pub(super) len: u64,
  mtime: (i64, i64),
  ctime: (i64, i64),
}

impl From<&fs::Metadata> for FileStamp {
  fn from(metadata: &fs::Metadata) -> Self {
    Self {
      dev: metadata.dev(),
      ino: metadata.ino(),
      len: metadata.len(),
      mtime: (metadata.mtime(), metadata.mtime_nsec()),
      ctime: (metadata.ctime(), metadata.ctime_nsec()),
    }
  }
}

#[derive(Debug, PartialEq, Eq)]
pub struct JsonlGeneration {
  main: FileStamp,
  sidecars: Vec<(OsString, FileStamp)>,
}

impl JsonlGeneration {
  #[must_use]
  pub fn retained_bytes(&self) -> usize {
    let bytes = std::mem::size_of::<Self>()
      + self.sidecars.capacity() * std::mem::size_of::<(OsString, FileStamp)>();
    self.sidecars.iter().fold(bytes, |total, (name, _)| {
      total.saturating_add(name.capacity())
    })
  }

  /// Returns the current generation, or `None` if there is no commit log file.
  ///
  /// # Errors
  ///
  /// Returns a storage error if directory or file inspection fails or the
  /// inspection task cannot complete.
  pub fn current(
    dir: &Path,
  ) -> impl Future<Output = Result<Option<Self>, StorageError>> + Send + 'static {
    let dir = dir.to_owned();
    async move {
      tokio::task::spawn_blocking(move || Self::inspect(&dir))
        .await
        .map_err(StorageError::failed)?
        .map_err(StorageError::failed)
    }
  }

  fn inspect(dir: &Path) -> io::Result<Option<Self>> {
    let Some(main) = commit_log(dir)? else {
      return Ok(None);
    };
    let mut sidecars = Vec::new();
    for entry in fs::read_dir(dir)? {
      let entry = entry?;
      let name = entry.file_name();
      if !name.to_str().is_some_and(is_sidecar_file_name) {
        continue;
      }
      match entry.metadata() {
        Ok(metadata) if metadata.is_file() => sidecars.push((name, FileStamp::from(&metadata))),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
      }
    }
    sidecars.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Ok(Some(Self { main, sidecars }))
  }
}

#[derive(Debug)]
pub struct JsonlSnapshot {
  memory: MemoryStorage,
  generation: JsonlGeneration,
  entries: Option<SnapshotEntries>,
}

impl JsonlSnapshot {
  /// # Errors
  pub async fn open(directory: &str, cx: &Context) -> Result<Option<Self>, StorageError> {
    Self::read_snapshot(directory, true, cx).await
  }

  pub fn open_documents<'a>(
    directory: &'a str,
    cx: &'a Context,
  ) -> impl Future<Output = Result<Option<Self>, StorageError>> + Send + 'a {
    Self::read_snapshot(directory, false, cx)
  }

  async fn read_snapshot(
    directory: &str,
    entries: bool,
    cx: &Context,
  ) -> Result<Option<Self>, StorageError> {
    let fs = native_env()?;
    let absolute = fs
      .absolute_path(directory, cx)
      .await
      .map_err(StorageError::failed)?;
    let dir = Path::new(&absolute);
    let Some(mut generation) = JsonlGeneration::current(dir).await? else {
      return Ok(None);
    };
    let main = fs
      .join_path(&[&absolute, MAIN_FILE], cx)
      .await
      .map_err(StorageError::failed)?;
    for _ in 0..SNAPSHOT_ATTEMPTS {
      let memory = MemoryStorage::new();
      let replay = JsonlStorage::recover(
        &fs,
        &absolute,
        &main,
        &memory,
        Target::Snapshot { entries },
        cx,
      )
      .await;
      let Some(observed) = JsonlGeneration::current(dir).await? else {
        return Ok(None);
      };
      if observed == generation {
        return Ok(Some(Self {
          memory,
          generation,
          entries: replay?,
        }));
      }
      generation = observed;
    }
    Err(StorageError::failed(io::Error::new(
      io::ErrorKind::WouldBlock,
      format!("session storage {directory} changed through {SNAPSHOT_ATTEMPTS} reads"),
    )))
  }

  #[must_use]
  pub fn into_generation(self) -> JsonlGeneration {
    self.generation
  }

  /// Reads the current document, or returns `None` if the address is absent.
  ///
  /// # Errors
  ///
  /// Returns a session error if lookup fails or the stored document cannot be
  /// read, materialized or decoded.
  pub fn document<'a, D: DocToken>(
    &'a self,
    token: &'a D,
    locator: D::Locator<'_>,
    cx: &'a Context,
  ) -> impl Future<Output = SessionResult<Option<D::Value>>> + Send + 'a {
    let address = token.address(locator);
    async move {
      let Some(record) = self
        .memory
        .find_document(&address, DocumentPoint::Current, cx)
        .await?
      else {
        return Ok(None);
      };
      let stored = self
        .memory
        .document(record.id, DocumentPoint::Current, cx)
        .await?
        .ok_or_else(|| {
          SessionError::error(format!(
            "Current document {} ({}) cannot be read",
            record.id, record.kind
          ))
        })?;
      let value = materialize_document(token, &stored)?;
      from_json(&JsonValue::Object(value))
        .map(Some)
        .map_err(SessionError::other)
    }
  }

  fn transcript(&self) -> Result<&SnapshotEntries, StorageError> {
    self
      .entries
      .as_ref()
      .ok_or_else(|| StorageError::request("A document-only snapshot cannot read entries"))
  }

  /// # Errors
  ///
  /// Returns a storage error if scanning any page fails.
  pub async fn visit_entries(
    &self,
    conversation: ConversationId,
    cx: &Context,
    visit: impl FnMut(EntryRecord) -> bool + Send,
  ) -> Result<(), StorageError> {
    self.transcript()?.read(conversation, cx, visit).await
  }
}

#[cfg(test)]
#[path = "snapshot_tests.rs"]
mod tests;
