use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use eukhe_chord::context::Context;
use eukhe_durable::errors::StorageError;
use eukhe_durable::storage::jsonl;

use super::import::import_for_project;
use super::{ImportError, SessionLocation};
use crate::session::OpenError;

#[derive(Debug)]
pub enum RecoveredSession {
  Durable,
  Legacy { name: Option<String> },
}

#[derive(Debug)]
enum Source {
  Absent,
  Empty,
  Durable,
  Legacy(PathBuf),
  Blocked(PathBuf),
  Occupied,
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
  match fs::symlink_metadata(path) {
    Ok(metadata) => Ok(Some(metadata)),
    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
    Err(error) => Err(error),
  }
}

fn inspect(dir: &Path, legacy: Option<&Path>, id: Option<&str>) -> io::Result<Source> {
  let target = metadata(dir)?;
  if target.as_ref().is_some_and(fs::Metadata::is_dir) && jsonl::has_commit_log(dir)? {
    return Ok(Source::Durable);
  }
  let file = legacy.map_or_else(|| dir.with_added_extension("jsonl"), Path::to_owned);
  let mut legacy = metadata(&file)?.map(|meta| (file, meta));
  if legacy.is_none() {
    if let Some(id) = id.filter(|id| {
      let name = std::ffi::OsStr::new(id);
      Path::new(name).file_name() == Some(name) && dir.file_name() != Some(name)
    }) {
      let named = dir.with_file_name(format!("{id}.jsonl"));
      legacy = metadata(&named)?.map(|meta| (named, meta));
    }
  }
  if let Some((file, meta)) = legacy {
    if !meta.is_file() {
      return Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("legacy session is not a regular file: {}", file.display()),
      ));
    }
    return Ok(if target.is_some() {
      Source::Blocked(file)
    } else {
      Source::Legacy(file)
    });
  }
  let Some(target) = target else {
    return Ok(Source::Absent);
  };
  if target.is_dir() && fs::read_dir(dir)?.next().transpose()?.is_none() {
    Ok(Source::Empty)
  } else {
    Ok(Source::Occupied)
  }
}

/// # Errors
pub fn can_import(legacy: &Path, dir: &Path) -> io::Result<bool> {
  Ok(match inspect(dir, None, None)? {
    Source::Absent => true,
    Source::Legacy(file) => file == legacy,
    Source::Empty | Source::Durable | Source::Blocked(_) | Source::Occupied => false,
  })
}

impl SessionLocation {
  fn explicit_legacy(&self) -> Option<&Path> {
    match self {
      Self::Durable(_) => None,
      Self::Legacy(file) => Some(file),
    }
  }

  /// # Errors
  pub fn vacant(&self) -> io::Result<bool> {
    let dir = self.storage_dir();
    Ok(matches!(
      inspect(&dir, self.explicit_legacy(), None)?,
      Source::Absent
    ))
  }

  /// # Errors
  pub fn saved(&self) -> io::Result<Option<Self>> {
    self.resolve(false)
  }

  /// # Errors
  pub fn movable(&self) -> io::Result<Option<Self>> {
    self.resolve(true)
  }

  fn resolve(&self, exclusive: bool) -> io::Result<Option<Self>> {
    let dir = self.storage_dir();
    let source = inspect(&dir, self.explicit_legacy(), None)?;
    if exclusive && matches!(source, Source::Blocked(_)) {
      return Ok(None);
    }
    Ok(match source {
      Source::Durable => Some(Self::Durable(dir)),
      Source::Legacy(file) | Source::Blocked(file) => Some(Self::Legacy(file)),
      Source::Absent | Source::Empty | Source::Occupied => None,
    })
  }

  /// # Errors
  pub async fn recover(&self, cx: &Context) -> Result<Option<RecoveredSession>, OpenError> {
    self.recover_for_project(None, cx).await
  }

  pub(crate) async fn recover_for_project(
    &self,
    project: Option<&Path>,
    cx: &Context,
  ) -> Result<Option<RecoveredSession>, OpenError> {
    recover(
      &self.storage_dir(),
      self.explicit_legacy(),
      None,
      project,
      cx,
    )
    .await
  }
}

pub(crate) async fn check_project(
  stored: &str,
  project: &Path,
) -> eukhe_durable::session::SessionResult<()> {
  use eukhe_durable::session::SessionError;

  if Path::new(stored) != project
    && tokio::fs::canonicalize(stored)
      .await
      .map_err(SessionError::other)?
      != project
  {
    return Err(SessionError::error(format!(
      "The session belongs to {stored}, not {}",
      project.display()
    )));
  }
  Ok(())
}

pub(crate) async fn recover(
  dir: &Path,
  legacy: Option<&Path>,
  id: Option<&str>,
  project: Option<&Path>,
  cx: &Context,
) -> Result<Option<RecoveredSession>, OpenError> {
  let storage_error = |error| OpenError::Storage {
    dir: dir.to_owned(),
    source: StorageError::failed(error),
  };
  match inspect(dir, legacy, id).map_err(storage_error)? {
    Source::Absent | Source::Empty => Ok(None),
    Source::Occupied => Err(storage_error(io::Error::new(
      io::ErrorKind::InvalidData,
      "occupied session directory has no complete commit log",
    ))),
    Source::Blocked(path) => Err(OpenError::Import {
      path,
      source: ImportError::AlreadyExists {
        path: dir.to_owned(),
      },
    }),
    Source::Durable => Ok(Some(RecoveredSession::Durable)),
    Source::Legacy(path) => {
      let report = import_for_project(&path, dir, project, cx)
        .await
        .map_err(|source| OpenError::Import {
          path: path.clone(),
          source,
        })?;
      tracing::info!(
        legacy = %path.display(),
        entries = report.entries,
        skipped_rows = report.skipped_rows,
        "imported legacy session"
      );
      Ok(Some(RecoveredSession::Legacy { name: report.name }))
    }
  }
}
