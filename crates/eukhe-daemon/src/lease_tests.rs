use super::*;

#[test]
fn process_start_id_reflects_the_platform_ladder() {
  // Linux answers from /proc (`proc:`); macOS/BSD answer
  // `ps:<lstart>` - the same ladder TS `getProcessStartId` walks.
  let start = get_process_start_id(std::process::id());
  assert!(start.is_some());
  let id = start.unwrap();
  assert!(id.starts_with("proc:") || id.starts_with("ps:"));
  assert!(get_process_start_id(0).is_none());
}

#[test]
fn runtime_lease_is_mandatory_and_shared_until_last_owner_drops() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("session.jsonl");
  std::fs::write(&path, "{}").unwrap();
  let lease = std::sync::Arc::new(acquire_runtime_session_lease(&path, dir.path()).unwrap());
  let shared = lease.clone();
  assert!(acquire_runtime_session_lease(&path, dir.path()).is_err());
  drop(lease);
  assert!(acquire_runtime_session_lease(&path, dir.path()).is_err());
  drop(shared);
  let next = acquire_runtime_session_lease(&path, dir.path()).unwrap();
  assert_eq!(next.session_path, canonical_session_path(&path));
}

#[test]
fn lease_conflicts_and_releases() {
  let dir = std::env::temp_dir().join(format!("pa-lease-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  std::env::set_var(SESSION_LEASES_ENABLED_ENV, "1");
  let session = dir.join("s.jsonl");
  std::fs::write(&session, "{}").unwrap();
  let lease = acquire_session_lease(Some(&session), &dir)
    .unwrap()
    .unwrap();
  // Second holder conflicts.
  let err = acquire_session_lease(Some(&session), &dir).unwrap_err();
  assert!(err.to_string().contains("already active"));
  lease.release();
  // Released lease can be acquired again.
  let second = acquire_session_lease(Some(&session), &dir)
    .unwrap()
    .unwrap();
  second.release();
  std::env::remove_var(SESSION_LEASES_ENABLED_ENV);
  let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_dead_owner_sweep_spares_live_and_unreadable_leases() {
  let dir = tempfile::tempdir().unwrap();
  let agent_dir = dir.path();
  let live_path = agent_dir.join("live.jsonl");
  std::fs::write(&live_path, "{}\n").unwrap();
  let live = acquire_runtime_session_lease(&live_path, agent_dir).unwrap();
  let dead_directory = {
    let dead_path = agent_dir.join("dead.jsonl");
    std::fs::write(&dead_path, "{}\n").unwrap();
    let directory = lease_directory(agent_dir, &canonical_session_path(&dead_path));
    fs::create_dir_all(&directory).unwrap();
    let owner = LeaseOwner {
      version: 1,
      token: "dead-holder".to_owned(),
      process: ProcessIdentity {
        pid: 0,
        process_start_id: get_process_start_id(0),
      },
      active_session_id: None,
      session_path: canonical_session_path(&dead_path)
        .to_string_lossy()
        .to_string(),
      created_at: crate::util::now_iso(),
    };
    fs::write(
      directory.join("owner.json"),
      serde_json::to_string_pretty(&owner).unwrap() + "\n",
    )
    .unwrap();
    directory
  };
  let stale_leftover = dead_directory.with_extension("lock.stale-1-abc");
  fs::create_dir_all(&stale_leftover).unwrap();
  let corrupt_directory = {
    let corrupt_path = agent_dir.join("corrupt.jsonl");
    std::fs::write(&corrupt_path, "{}\n").unwrap();
    let directory = lease_directory(agent_dir, &canonical_session_path(&corrupt_path));
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("owner.json"), "not json").unwrap();
    directory
  };

  assert_eq!(
    reclaim_dead_owner_leases(agent_dir),
    2,
    "the dead owner and the stale leftover are the only removals"
  );
  assert!(!dead_directory.exists());
  assert!(!stale_leftover.exists());
  assert!(
    corrupt_directory.exists(),
    "an unreadable owner keeps its lease, like the acquire path"
  );
  assert!(
    live.directory.exists(),
    "the sweep keeps the live owner's lease"
  );
  live.release();
}

/// The state a kill -9 mid-mutation leaves behind: a lease owned by
/// a dead process plus a brand-new guard its dead holder can never
/// remove. The open path must wait out the stale window and reclaim
/// both instead of failing while the reclaim is still seconds away.
#[test]
fn create_path_outlasts_a_fresh_guard_of_a_dead_holder() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("session.jsonl");
  std::fs::write(&path, "{}\n").unwrap();
  // `pid: 0` is provably dead through the same liveness ladder the
  // reclaimer applies to real crashed holders.
  let owner = LeaseOwner {
    version: 1,
    token: "dead-holder".to_owned(),
    process: ProcessIdentity {
      pid: 0,
      process_start_id: get_process_start_id(0),
    },
    active_session_id: None,
    session_path: canonical_session_path(&path).to_string_lossy().to_string(),
    created_at: crate::util::now_iso(),
  };
  let directory = lease_directory(dir.path(), &canonical_session_path(&path));
  std::fs::create_dir_all(&directory).unwrap();
  std::fs::write(
    directory.join("owner.json"),
    serde_json::to_string_pretty(&owner).unwrap() + "\n",
  )
  .unwrap();
  std::fs::create_dir(format!("{}.guard", directory.display())).unwrap();
  let started = std::time::Instant::now();
  let lease = acquire_runtime_session_lease(&path, dir.path()).unwrap();
  let elapsed = started.elapsed();
  assert!(
    elapsed >= STALE_GUARD_AFTER.saturating_sub(Duration::from_millis(250)),
    "the fresh guard was not waited out: {elapsed:?}"
  );
  // Generous ceiling: the reclaim fires right after the window, and
  // only a scheduler stall between iterations can stretch the gap.
  assert!(
    elapsed < STALE_GUARD_AFTER + THROUGH_STALE_SLACK + Duration::from_secs(10),
    "the stale reclaim overran its window: {elapsed:?}"
  );
  lease.release();
}

/// A guard past the stale window whose lease owner is alive is never
/// stolen: the open path waits out its deadline and fails instead of
/// breaking the live owner's append serialization (the bare guard
/// carries no identity, so the owner's liveness is all a steal can
/// consult).
#[test]
fn stale_guard_of_a_live_owner_is_never_stolen() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("session.jsonl");
  std::fs::write(&path, "{}\n").unwrap();
  let lease = acquire_runtime_session_lease(&path, dir.path()).unwrap();
  let guard = format!("{}.guard", lease.directory.display());
  std::fs::create_dir(&guard).unwrap();
  let old = std::time::SystemTime::now() - STALE_GUARD_AFTER - Duration::from_secs(1);
  std::fs::File::open(&guard)
    .unwrap()
    .set_modified(old)
    .unwrap();
  let started = std::time::Instant::now();
  let error = acquire_runtime_session_lease(&path, dir.path()).unwrap_err();
  let elapsed = started.elapsed();
  assert!(
    error
      .to_string()
      .contains("Could not coordinate session lease"),
    "unexpected error: {error}"
  );
  assert!(
    elapsed >= STALE_GUARD_AFTER,
    "the wait was cut short: {elapsed:?}"
  );
  assert!(
    elapsed < STALE_GUARD_AFTER + THROUGH_STALE_SLACK + Duration::from_secs(10),
    "the wait overran its deadline: {elapsed:?}"
  );
  assert!(
    std::fs::symlink_metadata(&guard)
      .unwrap()
      .file_type()
      .is_dir(),
    "the live owner's guard was stolen"
  );
  std::fs::remove_dir(&guard).unwrap();
  lease.release();
}

/// An owner whose start identity is unknown holds its lease only while
/// it refreshes owner.json: once the file is older than the stale
/// bound, the lease is taken over (before, it counted as alive forever).
#[test]
fn an_unverified_owner_that_stops_refreshing_loses_its_lease() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("session.jsonl");
  std::fs::write(&path, "{}\n").unwrap();
  let held = acquire_runtime_session_lease(&path, dir.path()).unwrap();
  let owner_path = held.directory.join("owner.json");
  let mut owner = read_owner(&held.directory).unwrap().unwrap();
  owner.process.process_start_id = None;
  fs::write(
    &owner_path,
    serde_json::to_string_pretty(&owner).unwrap() + "\n",
  )
  .unwrap();
  let refused_while_fresh = acquire_runtime_session_lease(&path, dir.path())
    .unwrap_err()
    .downcast_ref::<SessionAlreadyActiveError>()
    .is_some();
  let stale = std::time::SystemTime::now() - UNVERIFIED_OWNER_STALE_AFTER - Duration::from_secs(1);
  fs::File::open(&owner_path)
    .unwrap()
    .set_modified(stale)
    .unwrap();
  let taken = acquire_runtime_session_lease(&path, dir.path()).is_ok();
  assert_eq!((refused_while_fresh, taken), (true, true));
}

/// A stale-guard reclaim whose removal keeps failing must burn the
/// budget instead of spinning past it on immediate retries.
#[test]
fn stale_guard_reclaim_failure_stays_bounded() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("session.jsonl");
  std::fs::write(&path, "{}\n").unwrap();
  let owner = LeaseOwner {
    version: 1,
    token: "dead-holder".to_owned(),
    process: ProcessIdentity {
      pid: 0,
      process_start_id: get_process_start_id(0),
    },
    active_session_id: None,
    session_path: canonical_session_path(&path).to_string_lossy().to_string(),
    created_at: crate::util::now_iso(),
  };
  let directory = lease_directory(dir.path(), &canonical_session_path(&path));
  std::fs::create_dir_all(&directory).unwrap();
  std::fs::write(
    directory.join("owner.json"),
    serde_json::to_string_pretty(&owner).unwrap() + "\n",
  )
  .unwrap();
  let guard = format!("{}.guard", directory.display());
  std::fs::write(&guard, b"stale").unwrap();
  let old = std::time::SystemTime::now() - STALE_GUARD_AFTER - Duration::from_secs(1);
  std::fs::File::open(&guard)
    .unwrap()
    .set_modified(old)
    .unwrap();
  let started = std::time::Instant::now();
  let error = acquire_runtime_session_lease(&path, dir.path()).unwrap_err();
  let elapsed = started.elapsed();
  assert!(
    error
      .to_string()
      .contains("Could not coordinate session lease"),
    "unexpected open error: {error}"
  );
  assert!(
    elapsed < STALE_GUARD_AFTER + THROUGH_STALE_SLACK + Duration::from_secs(2),
    "the failed reclaim outlived its deadline: {elapsed:?}"
  );
  std::fs::remove_file(&guard).unwrap();
  let _ = fs::remove_dir_all(&directory);
}

#[test]
fn rename_target_contention_covers_exist_and_not_empty() {
  // TS: EEXIST and ENOTEMPTY are contention.
  for kind in [
    std::io::ErrorKind::AlreadyExists,
    std::io::ErrorKind::DirectoryNotEmpty,
  ] {
    assert!(is_rename_target_contention(&std::io::Error::from(kind)));
  }
}

#[test]
fn rename_target_contention_ignores_unrelated_failures() {
  // TS: EBUSY, permission and other codes are never contention (a
  // shared-open destination must surface, not read as a conflict).
  for error in [
    std::io::Error::from(std::io::ErrorKind::Other),
    std::io::Error::from(std::io::ErrorKind::PermissionDenied),
    std::io::Error::from(std::io::ErrorKind::ResourceBusy),
  ] {
    assert!(!is_rename_target_contention(&error));
  }
}
