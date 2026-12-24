use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MIN_STALE: Duration = Duration::from_secs(2);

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

fn held(path: &Path) -> io::Error {
  io::Error::new(
    io::ErrorKind::WouldBlock,
    format!("Lock file is already being held: {}", path.display()),
  )
}

fn removed(result: io::Result<()>) -> io::Result<()> {
  match result {
    Ok(()) => Ok(()),
    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
    Err(error) => Err(error),
  }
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
    match Self::create(&path, owner.as_deref()) {
      Ok(()) => Ok(LockDir { path, owner }),
      Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
        Self::judge_and_reclaim(&path, stale_after)?;
        match Self::create(&path, owner.as_deref()) {
          Ok(()) => Ok(LockDir { path, owner }),
          Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(held(&path)),
          Err(error) => Err(error),
        }
      }
      Err(error) => Err(error),
    }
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
    let owner = match &*PROCESS_START {
      Some(start) => format!(
        "{} {token}.{} {start}",
        std::process::id(),
        uuid::Uuid::new_v4()
      ),
      None => format!("{} {token}.{}", std::process::id(), uuid::Uuid::new_v4()),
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
      let (sec, nanos) = probe_mtime();
      set_mtime(path, sec, nanos)
    })();
    if result.is_err() {
      let _ = fs::remove_file(path.join("owner"));
      let _ = fs::remove_dir(path);
    }
    result
  }

  fn judge_and_reclaim(path: &Path, stale_after: Duration) -> io::Result<()> {
    let metadata = match fs::symlink_metadata(path) {
      Ok(metadata) => metadata,
      Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
      Err(error) => return Err(error),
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
  eukhe_types::platform::process::process_start_id(pid)
    .map(|start| start.split_whitespace().collect::<Vec<_>>().join("_"))
}

impl Drop for LockDir {
  fn drop(&mut self) {
    self.release();
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn lock_of(file: &Path) -> PathBuf {
    LockDir::path_for(file)
  }

  #[test]
  fn lock_is_an_empty_directory_and_cleans_up() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("auth.json");
    std::fs::write(&file, "{}").unwrap();
    {
      let _guard = LockDir::acquire(&file, MIN_STALE).unwrap();
      let path = lock_of(&file);
      let metadata = std::fs::metadata(&path).unwrap();
      assert!(metadata.is_dir(), "lock must be a directory");
      assert!(std::fs::read_dir(&path).unwrap().next().is_none());
    }
    assert!(!lock_of(&file).exists(), "release removes the directory");
  }

  #[test]
  fn mtime_matches_the_proper_lockfile_probe_shape() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("auth.json");
    std::fs::write(&file, "{}").unwrap();
    let _guard = LockDir::acquire(&file, MIN_STALE).unwrap();
    let modified = std::fs::metadata(lock_of(&file))
      .unwrap()
      .modified()
      .unwrap()
      .duration_since(std::time::UNIX_EPOCH)
      .unwrap();
    assert_eq!(modified.as_millis() % 1000, 5);
    assert!(
      modified.as_millis()
        >= std::time::SystemTime::now()
          .duration_since(std::time::UNIX_EPOCH)
          .unwrap()
          .as_millis()
    );
  }

  #[test]
  fn second_acquire_reports_contention() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    std::fs::write(&file, "{}").unwrap();
    let _guard = LockDir::acquire(&file, MIN_STALE).unwrap();
    let error = LockDir::acquire(&file, MIN_STALE).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
  }

  #[test]
  fn stale_lock_is_taken_over() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("auth.json");
    std::fs::write(&file, "{}").unwrap();
    let stale = lock_of(&file);
    std::fs::create_dir(&stale).unwrap();
    set_mtime(&stale, 1, 0).unwrap();
    let guard = LockDir::acquire(&file, MIN_STALE).unwrap();
    let metadata = std::fs::metadata(&stale).unwrap();
    assert!(metadata.is_dir());
    drop(guard);
    assert!(!stale.exists());
  }

  #[cfg(unix)]
  #[test]
  fn live_owned_lock_cannot_be_stolen_after_stale_age() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("harness_state.json");
    let guard =
      LockDir::acquire_owned_retrying(&file, Duration::from_secs(10), 1, MIN_STALE).unwrap();
    set_mtime(&guard.path, 1, 0).unwrap();
    let error =
      LockDir::acquire_owned_retrying(&file, Duration::from_secs(10), 1, MIN_STALE).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    guard.ensure_owned().unwrap();
  }

  #[cfg(unix)]
  #[test]
  fn dead_owned_lock_is_reclaimed_and_old_guard_cannot_remove_successor() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("harness_state.json");
    let old =
      LockDir::acquire_owned_retrying(&file, Duration::from_secs(10), 1, MIN_STALE).unwrap();
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead_pid = child.id();
    child.wait().unwrap();
    fs::write(old.path.join("owner"), format!("{dead_pid} dead-token\n")).unwrap();
    set_mtime(&old.path, 1, 0).unwrap();
    let next =
      LockDir::acquire_owned_retrying(&file, Duration::from_secs(10), 1, MIN_STALE).unwrap();
    assert!(old.ensure_owned().is_err());
    drop(old);
    next.ensure_owned().unwrap();
    drop(next);
    assert!(!LockDir::path_for(&file).exists());
  }

  #[cfg(unix)]
  #[test]
  fn recycled_pid_owned_lock_is_reclaimed() {
    let Some(start) = start_word(std::process::id()) else {
      return;
    };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("jobs.json");
    let path = LockDir::path_for(&file);
    fs::create_dir(&path).unwrap();
    let live = format!("{} earlier-token {start}\n", std::process::id());
    fs::write(path.join("owner"), &live).unwrap();
    set_mtime(&path, 1, 0).unwrap();
    let error =
      LockDir::acquire_owned_retrying(&file, Duration::from_secs(10), 1, MIN_STALE).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    let recycled = format!("{} earlier-token proc:another-start\n", std::process::id());
    fs::write(path.join("owner"), recycled).unwrap();
    set_mtime(&path, 1, 0).unwrap();
    let next =
      LockDir::acquire_owned_retrying(&file, Duration::from_secs(10), 1, MIN_STALE).unwrap();
    next.ensure_owned().unwrap();
  }

  #[cfg(unix)]
  #[test]
  fn unparseable_owned_lock_is_reclaimed_by_age() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("harness_state.json");
    let path = LockDir::path_for(&file);
    fs::create_dir(&path).unwrap();
    fs::write(path.join("owner"), [0xff]).unwrap();
    set_mtime(&path, 1, 0).unwrap();
    let next =
      LockDir::acquire_owned_retrying(&file, Duration::from_secs(10), 1, MIN_STALE).unwrap();
    next.ensure_owned().unwrap();
  }

  #[test]
  fn legacy_lock_file_is_removed_not_choked_on() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("auth.json");
    std::fs::write(&file, "{}").unwrap();
    std::fs::write(lock_of(&file), "legacy flock artifact").unwrap();
    let guard = LockDir::acquire(&file, MIN_STALE).unwrap();
    assert!(std::fs::metadata(lock_of(&file)).unwrap().is_dir());
    drop(guard);
    assert!(!lock_of(&file).exists());
  }
}
