use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Minimum staleness threshold, like proper-lockfile's floor.
const MIN_STALE: Duration = Duration::from_secs(2);

/// The mtime bump proper-lockfile's precision probe writes: the next whole
/// second plus 5ms, so a millisecond-precision filesystem records a time
/// that is "not on the second".
fn probe_mtime() -> (i64, i64) {
  let now_ms = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or_default(|duration| duration.as_millis() as i64);
  let seconds = (now_ms + 999).div_euclid(1000);
  (seconds, 5_000_000)
}

fn set_mtime(path: &Path, seconds: i64, nanoseconds: i64) -> io::Result<()> {
  use nix::sys::stat::{utimensat, UtimensatFlags};
  use nix::sys::time::TimeSpec;
  let time = TimeSpec::new(seconds, nanoseconds);
  utimensat(None, path, &time, &time, UtimensatFlags::FollowSymlink)?;
  Ok(())
}

/// The contention error every "another process holds this lock" answer
/// carries (the TS protocol's ELOCKED): a fresh foreign lock at acquire
/// time, or a live or not-yet-stale incumbent at judge time.
fn held(path: &Path) -> io::Error {
  io::Error::new(
    io::ErrorKind::WouldBlock,
    format!("Lock file is already being held: {}", path.display()),
  )
}

/// A removal whose path already vanished succeeds like any other: a
/// racing reclaimer that got there first left nothing to remove, which
/// is the state the caller wanted anyway.
fn removed(result: io::Result<()>) -> io::Result<()> {
  crate::platform::fs::missing(result).map(drop)
}

/// An exclusive cross-process lock on `{path}.lock`, released on drop by
/// removing the directory.
#[derive(Debug)]
pub struct LockDir {
  path: PathBuf,
  owner: Option<String>,
}

impl LockDir {
  /// Lock path for the guarded file, taken as given. proper-lockfile
  /// resolves the file first by default (`realpath: true`): a caller
  /// whose TS lock does that (the auth document) passes the real file,
  /// so symlinked aliases of one file share one lock.
  #[must_use]
  pub fn path_for(file: &Path) -> PathBuf {
    let mut path = file.as_os_str().to_os_string();
    path.push(".lock");
    PathBuf::from(path)
  }

  /// Acquire exclusively: create `{file}.lock` as an empty directory and
  /// bump its mtime. A fresh lock held by another process surfaces as
  /// [`io::ErrorKind::WouldBlock`] (the TS protocol's ELOCKED); callers
  /// own retry policy. A lock older than `stale_after` is removed and
  /// retried once, so a crashed holder cannot wedge the file.
  ///
  /// # Errors
  ///
  /// Returns [`io::ErrorKind::WouldBlock`] when a fresh lock is held by
  /// another process, and any underlying I/O error (missing parent,
  /// permissions, stale-reclaim failures) as-is.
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

  /// [`Self::acquire`] with a bounded retry: only a fresh foreign lock
  /// (`WouldBlock`) is retried, sleeping `interval` between attempts;
  /// any other error returns immediately, and the final `WouldBlock`
  /// is returned after the last attempt.
  ///
  /// # Errors
  ///
  /// The last [`io::ErrorKind::WouldBlock`] when all attempts contend;
  /// other I/O errors as-is.
  pub fn acquire_retrying(
    file: &Path,
    stale_after: Duration,
    attempts: u32,
    interval: Duration,
  ) -> io::Result<Self> {
    Self::retry_acquire(attempts, interval, || Self::acquire(file, stale_after))
  }

  /// Acquire a harness-state lock with a PID and per-process token.
  /// Only a provably dead owner can be reclaimed after `stale_after`.
  ///
  /// # Errors
  ///
  /// Returns lock contention or an I/O error from acquisition.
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

  /// The bounded retry both acquire paths share: only a fresh foreign
  /// lock (`WouldBlock`) is retried, sleeping `interval` between
  /// attempts; any other error returns immediately, and the final
  /// `WouldBlock` is returned after the last attempt.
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

  /// Check that an owned lock is still held before writing its state file.
  ///
  /// # Errors
  ///
  /// Returns an error if the owner file no longer matches this guard.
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

  /// True only when the recorded owner is malformed or provably gone:
  /// `kill(pid, 0)` answers `ESRCH` (`EPERM` means a live process of
  /// another user, which still owns the lock), or the owner recorded a
  /// start identity and the pid now has another one (a recycled pid).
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
    // A start identity the platform cannot show now counts as the
    // owner's: to take over a live owner's lock is worse than to wait.
    words.next().is_some_and(|recorded_start| {
      start_word(pid.unsigned_abs()).is_some_and(|current| current != recorded_start.trim())
    })
  }

  /// The mkdir is the acquisition signal: EEXIST is the only collision.
  /// An owned lock writes its private `owner` file before the mtime
  /// probe; any failure removes the half-built lock.
  fn create(path: &Path, owner: Option<&str>) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir(path)?;
    let result = (|| {
      if let Some(owner) = owner {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        fs::write(path.join("owner"), format!("{owner}\n"))?;
        fs::set_permissions(path.join("owner"), fs::Permissions::from_mode(0o600))?;
      }
      let (sec, nanos) = probe_mtime();
      set_mtime(path, sec, nanos)
    })();
    if result.is_err() {
      // Best-effort cleanup of the half-built lock; the creation
      // error is the one surfaced.
      let _ = fs::remove_file(path.join("owner"));
      let _ = fs::remove_dir(path);
    }
    result
  }

  /// Decide the fate of an incumbent at `path`. Returns only when the
  /// incumbent was removed (or vanished) and acquisition may be retried;
  /// surfaces `WouldBlock` while a live or not-yet-stale lock holds it.
  fn judge_and_reclaim(path: &Path, stale_after: Duration) -> io::Result<()> {
    let Some(metadata) = crate::platform::fs::missing(fs::symlink_metadata(path))? else {
      // Removed meanwhile: retry the create.
      return Ok(());
    };
    if metadata.is_file() {
      if Self::legacy_flock_held(path) {
        return Err(held(path));
      }
      // A racing reclaim removed it first: retry the create.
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
        // Stale: remove and let the caller retry. A racing holder
        // released it first: retry the create.
        removed(fs::remove_dir(path))?;
        return Ok(());
      }
    }
    // Live lock: contention.
    Err(held(path))
  }

  /// True while another process holds the pre-compat flock on a legacy
  /// lock FILE. Its absence (or an unopenable path) means nobody guards
  /// it, so the artifact can be reclaimed safely.
  fn legacy_flock_held(path: &Path) -> bool {
    let Ok(file) = fs::OpenOptions::new().write(true).open(path) else {
      return false;
    };
    matches!(file.try_lock(), Err(fs::TryLockError::WouldBlock))
  }

  /// Release: remove the lock directory. A missing directory means someone
  /// else already reclaimed it (e.g. a stale takeover) - matching the TS
  /// release, which tolerates ENOENT. Other failures are surfaced to the
  /// trace log; `Drop` cannot propagate.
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

/// The start identity of process `pid` as one word of an `owner` file (its
/// whitespace runs as `_`), or `None` when the platform shows none.
fn start_word(pid: u32) -> Option<String> {
  eukhe_types::platform::process::process_start_id(pid)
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
