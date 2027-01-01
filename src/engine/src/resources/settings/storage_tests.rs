use super::*;

#[test]
fn in_memory_round_trip() {
  let storage = InMemorySettingsStorage::default();
  storage
    .with_lock(SettingsScope::Global, &mut |current| {
      assert_eq!(current, None);
      Some(r#"{ "theme": "eukhe" }"#.to_string())
    })
    .unwrap();
  storage
    .with_lock(SettingsScope::Global, &mut |current| {
      assert!(current.unwrap().contains("eukhe"));
      None
    })
    .unwrap();
}

#[test]
fn file_storage_read_modify_write() {
  let dir = tempfile::tempdir().unwrap();
  let storage = FileSettingsStorage::new(dir.path().join("cwd"), dir.path().join("agent"));
  storage
    .with_lock(SettingsScope::Global, &mut |current| {
      assert_eq!(current, None);
      Some(r#"{ "defaultProvider": "local-inference" }"#.to_string())
    })
    .unwrap();
  let path = dir.path().join("agent").join("settings.json");
  let content = fs::read_to_string(&path).unwrap();
  assert!(content.contains("local-inference"));
  // Owner-only mode.
  assert_eq!(eukhe_platform::perms::file_mode(&path), Some(0o600));
}

/// The helper's TS-parity contract: the default takes NO fsync branch
/// (the served-path counter stays flat — TS `writeFileAtomicSync` without
/// `options.fsync`), the opt-in takes exactly one, and both land the
/// exact bytes through the private temp + rename.
#[test]
fn atomic_write_default_skips_fsync_and_opt_in_takes_exactly_one() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("state.json");

  let before = opt_in_fsync_calls();
  atomic_write_with(&path, "default bytes\n", AtomicWriteOptions::default()).unwrap();
  assert_eq!(
    opt_in_fsync_calls(),
    before,
    "TS-default write must not sync"
  );

  atomic_write_with(&path, "durable bytes\n", AtomicWriteOptions { fsync: true }).unwrap();
  assert_eq!(
    opt_in_fsync_calls(),
    before + 1,
    "the opt-in must sync once"
  );

  assert_eq!(fs::read_to_string(&path).unwrap(), "durable bytes\n");
  assert_eq!(eukhe_platform::perms::file_mode(&path), Some(0o600));
  // The temp never leaks: only the destination remains.
  let names: Vec<String> = fs::read_dir(path.parent().unwrap())
    .unwrap()
    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
    .collect();
  assert_eq!(names, ["state.json".to_string()]);
}

/// Per-call-site served-path oracle: the settings write goes through
/// the real `with_lock` writer and takes exactly one fsync branch (user
/// settings are not regenerable), landing the exact document bytes.
#[test]
fn settings_write_takes_exactly_one_fsync() {
  let dir = tempfile::tempdir().unwrap();
  let storage = FileSettingsStorage::new(dir.path().join("cwd"), dir.path().join("agent"));
  let document = "{ \"defaultProvider\": \"local-inference\" }";
  let before = opt_in_fsync_calls();
  storage
    .with_lock(SettingsScope::Global, &mut |_| Some(document.to_string()))
    .unwrap();
  assert_eq!(
    opt_in_fsync_calls(),
    before + 1,
    "the settings write must flush the temp file before the rename"
  );
  let path = dir.path().join("agent").join("settings.json");
  assert_eq!(fs::read_to_string(&path).unwrap(), document);
}

#[test]
fn read_arm_serves_content_and_survives_writes() {
  let dir = tempfile::tempdir().unwrap();
  let storage = FileSettingsStorage::new(dir.path().join("cwd"), dir.path().join("agent"));
  let global = dir.path().join("agent").join("settings.json");
  // Absent document: `Ok(None)`, like `with_lock`'s read arm.
  assert_eq!(storage.read(SettingsScope::Global).unwrap(), None);
  assert!(!global.exists());
  // A write through the full protocol; the next read re-reads the new
  // identity (the atomic rename replaced the inode).
  storage
    .with_lock(SettingsScope::Global, &mut |current| {
      assert_eq!(current, None);
      Some(r#"{ "theme": "eukhe" }"#.to_string())
    })
    .unwrap();
  assert_eq!(
    storage.read(SettingsScope::Global).unwrap().as_deref(),
    Some(r#"{ "theme": "eukhe" }"#)
  );
  // A second manager over the same paths reads the same content
  // (per-instance state is untouched; the document is shared).
  let other = FileSettingsStorage::new(dir.path().join("cwd"), dir.path().join("agent"));
  assert_eq!(
    other.read(SettingsScope::Global).unwrap().as_deref(),
    Some(r#"{ "theme": "eukhe" }"#)
  );
  // An external in-place rewrite changes the mtime: the identity no
  // longer matches and the read re-reads fresh.
  std::fs::write(&global, r#"{ "theme": "dark" }"#).unwrap();
  assert_eq!(
    storage.read(SettingsScope::Global).unwrap().as_deref(),
    Some(r#"{ "theme": "dark" }"#)
  );
  // An external atomic-rename write changes the inode: same re-read.
  let tmp = global.with_extension("json.tmp-ext");
  std::fs::write(&tmp, r#"{ "theme": "ink" }"#).unwrap();
  std::fs::rename(&tmp, &global).unwrap();
  assert_eq!(
    storage.read(SettingsScope::Global).unwrap().as_deref(),
    Some(r#"{ "theme": "ink" }"#)
  );
}

#[test]
fn read_arm_error_matches_with_lock_read() {
  let dir = tempfile::tempdir().unwrap();
  let agent = dir.path().join("agent");
  std::fs::create_dir_all(agent.join("settings.json")).unwrap();
  let storage = FileSettingsStorage::new(dir.path().join("cwd"), &agent);
  assert!(storage.read(SettingsScope::Global).is_err());
}

#[test]
fn read_arm_default_is_with_lock_read() {
  // The trait default delegates to `with_lock`: the in-memory backend
  // serves through its own protocol, unchanged.
  let storage = InMemorySettingsStorage::default();
  storage
    .with_lock(SettingsScope::Global, &mut |current| {
      let _ = current;
      Some(r#"{ "theme": "eukhe" }"#.to_string())
    })
    .unwrap();
  assert_eq!(
    storage.read(SettingsScope::Global).unwrap().as_deref(),
    Some(r#"{ "theme": "eukhe" }"#)
  );
  assert_eq!(storage.read(SettingsScope::Project).unwrap(), None);
}

/// A relative agent dir (a relative `EUKHE_CODING_AGENT_DIR`)
/// locks and loads: the lock probe's `utimensat` resolves relative lock
/// paths against `AT_FDCWD`, and the settings document under it is
/// read back under the same lock.
#[test]
fn relative_agent_dir_locks_and_loads() {
  let cwd = tempfile::tempdir().unwrap();
  let previous = std::env::current_dir().unwrap();
  std::env::set_current_dir(cwd.path()).unwrap();
  let relative = std::path::PathBuf::from("relative-agent");
  let storage = FileSettingsStorage::new(cwd.path(), &relative);
  let written = storage.with_lock(SettingsScope::Global, &mut |current| {
    assert_eq!(current, None);
    Some(r#"{ "theme": "eukhe" }"#.to_string())
  });
  let read = storage.with_lock(SettingsScope::Global, &mut |current| {
    assert!(current.unwrap().contains("eukhe"));
    None
  });
  std::env::set_current_dir(previous).unwrap();
  written.unwrap();
  read.unwrap();
  // Assert through the temp cwd: the relative path itself only
  // resolves from inside the chdir window.
  assert!(cwd.path().join(&relative).join("settings.json").exists());
}

#[test]
fn a_panicking_update_leaves_the_previous_document_readable() {
  let storage = InMemorySettingsStorage::default();
  let scope = SettingsScope::Global;
  storage
    .with_lock(scope, &mut |_| Some("{}".into()))
    .unwrap();
  assert!(std::panic::catch_unwind(|| {
    storage.with_lock(scope, &mut |_| panic!("interrupted update"))
  })
  .is_err());
  assert_eq!(storage.read(scope).unwrap().as_deref(), Some("{}"));
}
