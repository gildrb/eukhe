use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MIN_STALE: Duration = Duration::from_secs(2);

fn probe_mtime() -> io::Result<(i64, i64)> {
  let now_ms = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or_default(|duration| duration.as_millis());
  let seconds = i64::try_from(now_ms.div_ceil(1000)).map_err(io::Error::other)?;
  Ok((seconds, 5_000_000))
}

fn set_mtime(path: &Path, seconds: i64, nanoseconds: i64) -> io::Result<()> {
  use nix::sys::stat::{utimensat, UtimensatFlags};
  use nix::sys::time::TimeSpec;
  let time = TimeSpec::new(seconds, nanoseconds);
  utimensat(None, path, &time, &time, UtimensatFlags::FollowSymlink)?;
  Ok(())
}

fn held(path: &Path) -> io::Error {
  io::Error::new(
    io::ErrorKind::WouldBlock,
    format!("Lock file is already being held: {}", path.display()),
  )
}

fn removed(result: io::Result<()>) -> io::Result<()> {
  crate::fs::missing(result).map(drop)
}

#[derive(Debug)]
pub struct LockDir {
  path: PathBuf,
  owner: Option<String>,
}

impl LockDir {
  #[must_use]
  pub fn path_for(file: &Path) -> PathBuf {
    let mut path = file.as_os_str().to_os_string();
    path.push(".lock");
    PathBuf::from(path)
  }

  /// # Errors
  pub fn acquire(file: &Path, stale_after: Duration) -> io::Result<Self> {
    Self::acquire_with_owner(file, stale_after, None)
  }

  fn acquire_with_owner(
    file: &Path,
    stale_after: Duration,
    owner: Option<String>,
  ) -> io::Result<Self> {
    let path = Self::path_for(file);
    let stale_after = stale_after.max(MIN_STALE);
    if let Err(error) = Self::create(&path, owner.as_deref()) {
      if error.kind() != io::ErrorKind::AlreadyExists {
        return Err(error);
      }
      Self::judge_and_reclaim(&path, stale_after)?;
      // The judge path removed (or raced away) the incumbent: one
      // fresh attempt; a reappearing rival is contention.
      if let Err(error) = Self::create(&path, owner.as_deref()) {
        return if error.kind() == io::ErrorKind::AlreadyExists {
          Err(held(&path))
        } else {
          Err(error)
        };
      }
    }
    Ok(LockDir { path, owner })
  }

  /// # Errors
  pub fn acquire_retrying(
    file: &Path,
    stale_after: Duration,
    attempts: u32,
    interval: Duration,
  ) -> io::Result<Self> {
    Self::retry_acquire(attempts, interval, || Self::acquire(file, stale_after))
  }

  /// # Errors
  pub fn acquire_owned_retrying(
    file: &Path,
    stale_after: Duration,
    attempts: u32,
    interval: Duration,
  ) -> io::Result<Self> {
    static PROCESS_TOKEN: std::sync::OnceLock<uuid::Uuid> = std::sync::OnceLock::new();
    static PROCESS_START: std::sync::LazyLock<Option<String>> =
      std::sync::LazyLock::new(|| start_word(std::process::id()));
    let token = PROCESS_TOKEN.get_or_init(uuid::Uuid::new_v4);
    let owner = if let Some(start) = &*PROCESS_START {
      format!(
        "{} {token}.{} {start}",
        std::process::id(),
        uuid::Uuid::new_v4()
      )
    } else {
      format!("{} {token}.{}", std::process::id(), uuid::Uuid::new_v4())
    };
    Self::retry_acquire(attempts, interval, || {
      Self::acquire_with_owner(file, stale_after, Some(owner.clone()))
    })
  }

  fn retry_acquire(
    attempts: u32,
    interval: Duration,
    acquire: impl Fn() -> io::Result<Self>,
  ) -> io::Result<Self> {
    let mut attempt = 0;
    loop {
      match acquire() {
        Ok(guard) => return Ok(guard),
        Err(error) if error.kind() != io::ErrorKind::WouldBlock => return Err(error),
        Err(error) => {
          attempt += 1;
          if attempt >= attempts {
            return Err(error);
          }
          std::thread::sleep(interval);
        }
      }
    }
  }

  /// # Errors
  pub fn ensure_owned(&self) -> io::Result<()> {
    if self
      .owner
      .as_ref()
      .is_some_and(|owner| !Self::owner_matches(&self.path, owner))
    {
      return Err(io::Error::other(format!(
        "harness state lock lost: {}",
        self.path.display()
      )));
    }
    Ok(())
  }

  fn owner_matches(path: &Path, owner: &str) -> bool {
    fs::read_to_string(path.join("owner")).is_ok_and(|recorded| recorded.trim() == owner)
  }

  fn owner_dead(recorded: &str) -> bool {
    let mut words = recorded.trim().splitn(3, ' ');
    let (Some(pid), Some(token)) = (words.next(), words.next()) else {
      return true;
    };
    if token.is_empty() {
      return true;
    }
    let Ok(pid) = pid.parse::<i32>() else {
      return true;
    };
    if pid <= 0 {
      return true;
    }
    if matches!(
      nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None),
      Err(nix::errno::Errno::ESRCH)
    ) {
      return true;
    }
    words.next().is_some_and(|recorded_start| {
      start_word(pid.unsigned_abs()).is_some_and(|current| current != recorded_start.trim())
    })
  }

  fn create(path: &Path, owner: Option<&str>) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir(path)?;
    let result = (|| {
      if let Some(owner) = owner {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        fs::write(path.join("owner"), format!("{owner}\n"))?;
        fs::set_permissions(path.join("owner"), fs::Permissions::from_mode(0o600))?;
      }
      let (sec, nanos) = probe_mtime()?;
      set_mtime(path, sec, nanos)
    })();
    if result.is_err() {
      let _ = fs::remove_file(path.join("owner"));
      let _ = fs::remove_dir(path);
    }
    result
  }

  fn judge_and_reclaim(path: &Path, stale_after: Duration) -> io::Result<()> {
    let Some(metadata) = crate::fs::missing(fs::symlink_metadata(path))? else {
      // Removed meanwhile: retry the create.
      return Ok(());
    };
    if metadata.is_file() {
      if Self::legacy_flock_held(path) {
        return Err(held(path));
      }
      removed(fs::remove_file(path))?;
      return Ok(());
    }
    if metadata.is_dir() {
      let modified = metadata.modified()?;
      let age = std::time::SystemTime::now()
        .duration_since(modified)
        .unwrap_or_default();
      if age > stale_after {
        let owner_path = path.join("owner");
        let recorded = fs::read_to_string(&owner_path).ok();
        if recorded
          .as_deref()
          .is_some_and(|owner| !Self::owner_dead(owner))
        {
          return Err(held(path));
        }
        removed(fs::remove_file(&owner_path))?;
        removed(fs::remove_dir(path))?;
        return Ok(());
      }
    }
    Err(held(path))
  }

  fn legacy_flock_held(path: &Path) -> bool {
    let Ok(file) = fs::OpenOptions::new().write(true).open(path) else {
      return false;
    };
    matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock))
  }

  pub fn release(&self) {
    if let Some(owner) = &self.owner {
      if !Self::owner_matches(&self.path, owner) {
        return;
      }
      if let Err(error) = fs::remove_file(self.path.join("owner")) {
        tracing::warn!("failed to release lock {}: {error}", self.path.display());
        return;
      }
    }
    if let Err(error) = removed(fs::remove_dir(&self.path)) {
      tracing::warn!("failed to release lock {}: {error}", self.path.display());
    }
  }
}

fn start_word(pid: u32) -> Option<String> {
  crate::process::process_start_id(pid)
    .map(|start| start.split_whitespace().collect::<Vec<_>>().join("_"))
}

impl Drop for LockDir {
  fn drop(&mut self) {
    self.release();
  }
}

#[cfg(test)]
#[path = "lock_dir_tests.rs"]
mod tests;
