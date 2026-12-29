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
  // Ceil to the next second plus 5ms, so millisecond-precision
  // filesystems never record a time "on the second".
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
  // Age it past the staleness threshold.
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
  let old = LockDir::acquire_owned_retrying(&file, Duration::from_secs(10), 1, MIN_STALE).unwrap();
  let mut child = std::process::Command::new("true").spawn().unwrap();
  let dead_pid = child.id();
  child.wait().unwrap();
  fs::write(old.path.join("owner"), format!("{dead_pid} dead-token\n")).unwrap();
  set_mtime(&old.path, 1, 0).unwrap();
  let next = LockDir::acquire_owned_retrying(&file, Duration::from_secs(10), 1, MIN_STALE).unwrap();
  assert!(old.ensure_owned().is_err());
  drop(old);
  next.ensure_owned().unwrap();
  drop(next);
  assert!(!LockDir::path_for(&file).exists());
}

/// A stale-aged owned lock whose pid is alive but names another process
/// than the one that took it (a recycled pid: its start identity
/// differs) is reclaimed; with the owner's own start identity it is not.
#[cfg(unix)]
#[test]
fn recycled_pid_owned_lock_is_reclaimed() {
  let Some(start) = start_word(std::process::id()) else {
    return; // the platform shows no start identity: pid-only, as before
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
  let next = LockDir::acquire_owned_retrying(&file, Duration::from_secs(10), 1, MIN_STALE).unwrap();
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
  let next = LockDir::acquire_owned_retrying(&file, Duration::from_secs(10), 1, MIN_STALE).unwrap();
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
