use std::path::PathBuf;

use eukhe_bend::rules::fsmode::{Cwd, Stat};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum CwdError {
  #[error("a session needs a working directory")]
  Missing,
  #[error("working directory {} is gone", .0.display())]
  Gone(PathBuf),
  #[error("working directory {} is not a directory", .0.display())]
  NotADirectory(PathBuf),
  #[error("working directory not checked: {0}")]
  Unchecked(String),
}

/// # Errors
pub(crate) fn session_cwd(cwd: Option<&str>) -> Result<PathBuf, CwdError> {
  let stat = match cwd.map(std::fs::metadata) {
    Some(Ok(found)) if found.is_dir() => Stat::Dir,
    Some(Ok(_)) => Stat::File,
    Some(Err(_)) | None => Stat::Absent,
  };
  let verdict = eukhe_bend::rules::fsmode::session_cwd(cwd, stat)
    .map_err(|error| CwdError::Unchecked(error.to_string()))?;
  let path = || PathBuf::from(cwd.unwrap_or_default());
  match verdict {
    Cwd::Opened => Ok(path()),
    Cwd::NeedsCwd => Err(CwdError::Missing),
    Cwd::Gone => Err(CwdError::Gone(path())),
    Cwd::NotDir => Err(CwdError::NotADirectory(path())),
  }
}
