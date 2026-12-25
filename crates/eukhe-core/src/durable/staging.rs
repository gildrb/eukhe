pub(crate) mod rule;
#[cfg(test)]
mod tests;

use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::platform::fs::{rename_no_replace, sync_directory};

const LOCK_SUFFIX: &str = ".lock";

const MAIN_FILE: &str = "main.jsonl";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StagingKind {
  Import,
  Fork,
}

impl StagingKind {
  fn label(self) -> &'static str {
    match self {
      Self::Import => "import",
      Self::Fork => "fork",
    }
  }
}

pub(crate) fn staging_dir(target: &Path, kind: StagingKind) -> Option<(PathBuf, PathBuf)> {
  let name = target.file_name()?.to_str()?;
  let parent = match target.parent()? {
    parent if parent.as_os_str().is_empty() => PathBuf::from("."),
    parent => parent.to_owned(),
  };
  let staging = parent.join(format!(
    ".{name}.{}-{}",
    kind.label(),
    uuid::Uuid::new_v4().simple()
  ));
  staging.to_str()?;
  Some((parent, staging))
}

fn lock_path(staging: &Path) -> PathBuf {
  let mut name = staging.as_os_str().to_owned();
  name.push(LOCK_SUFFIX);
  PathBuf::from(name)
}

pub(crate) async fn remove_failed_staging(staging: &Path, what: &str) {
  if tokio::fs::try_exists(staging).await.unwrap_or(true) {
    if let Err(cleanup) = tokio::fs::remove_dir_all(staging).await {
      tracing::warn!(
        staging = %staging.display(),
        error = %cleanup,
        "failed to remove the staging directory of a failed {what}"
      );
    }
  }
}

#[derive(Debug)]
pub(crate) struct StagingLock {
  path: PathBuf,
  _file: File,
}

impl Drop for StagingLock {
  fn drop(&mut self) {
    if let Err(error) = std::fs::remove_file(&self.path) {
      if error.kind() != io::ErrorKind::NotFound {
        tracing::warn!(
            lock = %self.path.display(),
            %error,
            "failed to remove a staging lock file"
        );
      }
    }
  }
}

/// # Errors
pub(crate) fn lock_staging(staging: &Path) -> io::Result<StagingLock> {
  let path = lock_path(staging);
  let file = std::fs::OpenOptions::new()
    .write(true)
    .create_new(true)
    .open(&path)?;
  file.lock()?;
  Ok(StagingLock { path, _file: file })
}

#[derive(Debug)]
pub(crate) enum PublishError {
  TargetExists,
  Step {
    action: &'static str,
    path: PathBuf,
    source: io::Error,
  },
}

/// # Errors
pub(crate) async fn publish(
  staging: &Path,
  target: &Path,
  parent: &Path,
) -> Result<(), PublishError> {
  let (staging, target, parent) = (staging.to_owned(), target.to_owned(), parent.to_owned());
  let staging_path = staging.clone();
  tokio::task::spawn_blocking(move || {
    let mut pending = vec![staging.clone()];
    while let Some(dir) = pending.pop() {
      for entry in std::fs::read_dir(&dir).map_err(step("read directory", &dir))? {
        let entry = entry.map_err(step("read directory", &dir))?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(step("inspect", &path))?;
        if file_type.is_dir() {
          pending.push(path);
        } else if file_type.is_file() {
          File::open(&path)
            .and_then(|file| file.sync_all())
            .map_err(step("sync", &path))?;
        }
      }
      sync_directory(&dir).map_err(step("sync", &dir))?;
    }
    let taken = match rename_no_replace(&staging, &target) {
      Ok(()) => false,
      Err(error) if error.kind() == io::ErrorKind::AlreadyExists => true,
      Err(error) => return Err(step("move staged storage into", &target)(error)),
    };
    if !rule::moved(taken) {
      return Err(PublishError::TargetExists);
    }
    sync_directory(&parent).map_err(step("sync", &parent))
  })
  .await
  .map_err(|join| PublishError::Step {
    action: "publish",
    path: staging_path,
    source: io::Error::other(join),
  })?
}

fn step<'a>(action: &'static str, path: &'a Path) -> impl FnOnce(io::Error) -> PublishError + 'a {
  move |source| PublishError::Step {
    action,
    path: path.to_owned(),
    source,
  }
}

#[derive(Debug, Default)]
pub struct StagingSweep {
  pub removed: Vec<PathBuf>,
  pub failed: Vec<(PathBuf, io::Error)>,
}

/// # Errors
pub fn sweep_stale_staging_dirs(roots: &[&Path]) -> io::Result<StagingSweep> {
  let now = SystemTime::now();
  let mut sweep = StagingSweep::default();
  for root in roots {
    match std::fs::read_dir(root) {
      Ok(_) => {}
      Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
      Err(error) => return Err(error),
    }
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
      let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
        Err(error) => {
          sweep.failed.push((dir, error));
          continue;
        }
      };
      let mut listed = Vec::new();
      for entry in entries {
        let entry = match entry {
          Ok(entry) => entry,
          Err(error) => {
            sweep.failed.push((dir.clone(), error));
            continue;
          }
        };
        let path = entry.path();
        match form(&entry) {
          Err(error) => sweep.failed.push((path, error)),
          Ok(form) => listed.push((path, entry.file_name().into_string().ok(), form)),
        }
      }
      let seens: Vec<rule::Seen<'_>> = listed
        .iter()
        .map(|(_, name, form)| rule::Seen {
          name: name.as_deref(),
          form: *form,
        })
        .collect();
      let mets = rule::meet(&seens);
      for ((path, _, _), met) in listed.iter().zip(mets) {
        let swept = match met {
          rule::Met::Leftover => sweep_judged(path, rule::Cand::Dir, now),
          rule::Met::Orphan => sweep_judged(path, rule::Cand::Lock, now),
          rule::Met::Descend => {
            pending.push(path.clone());
            continue;
          }
          rule::Met::Keep => continue,
        };
        match swept {
          Ok(true) => sweep.removed.push(path.clone()),
          Ok(false) => {}
          Err(error) if error.kind() == io::ErrorKind::NotFound => {}
          Err(error) => sweep.failed.push((path.clone(), error)),
        }
      }
    }
  }
  Ok(sweep)
}

fn form(entry: &std::fs::DirEntry) -> io::Result<rule::Form> {
  let file_type = entry.file_type()?;
  Ok(if file_type.is_dir() {
    rule::Form::Dir {
      main: std::fs::symlink_metadata(entry.path().join(MAIN_FILE))
        .is_ok_and(|metadata| metadata.is_file()),
    }
  } else if file_type.is_file() {
    rule::Form::File
  } else {
    rule::Form::Other
  })
}

fn take_lock(lock: &Path) -> io::Result<Option<File>> {
  let file = match std::fs::OpenOptions::new().write(true).open(lock) {
    Ok(file) => file,
    Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
    Err(error) => return Err(error),
  };
  match file.try_lock() {
    Ok(()) => Ok(Some(file)),
    Err(TryLockError::Error(error)) => Err(error),
    Err(TryLockError::WouldBlock) => Err(io::Error::from(io::ErrorKind::WouldBlock)),
  }
}

fn sweep_judged(path: &Path, cand: rule::Cand, now: SystemTime) -> io::Result<bool> {
  let lock = match cand {
    rule::Cand::Dir => lock_path(path),
    rule::Cand::Lock => path.to_owned(),
  };
  let (probe, _held) = match take_lock(&lock) {
    Ok(Some(file)) => (rule::Probe::Free, Some(file)),
    Ok(None) => (rule::Probe::Absent, None),
    Err(error) if error.kind() == io::ErrorKind::WouldBlock => (rule::Probe::Held, None),
    Err(error) => return Err(error),
  };
  let own = std::fs::symlink_metadata(path)?.modified()?;
  let inner = match cand {
    rule::Cand::Dir => {
      let mut inner = Vec::new();
      for entry in std::fs::read_dir(path)? {
        inner.push(entry?.metadata()?.modified()?);
      }
      inner
    }
    rule::Cand::Lock => Vec::new(),
  };
  match rule::judge(cand, probe, now, own, &inner) {
    rule::Plan::Keep => Ok(false),
    rule::Plan::RemoveDir => {
      std::fs::remove_dir_all(path)?;
      Ok(true)
    }
    rule::Plan::RemoveDirAndLock => {
      std::fs::remove_dir_all(path)?;
      match std::fs::remove_file(&lock) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
      }
      Ok(true)
    }
    rule::Plan::RemoveFile => {
      std::fs::remove_file(path)?;
      Ok(true)
    }
  }
}
