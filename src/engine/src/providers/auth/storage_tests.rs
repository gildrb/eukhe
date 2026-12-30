use super::*;

#[test]
fn the_backends_over_one_document_share_its_refresh_flights() {
  let dir = tempfile::tempdir().unwrap();
  let first = FileAuthStorageBackend::new(dir.path().join("auth.json"));
  let second = FileAuthStorageBackend::new(dir.path().join("auth.json"));
  let other = FileAuthStorageBackend::new(dir.path().join("other.json"));
  assert_eq!(
    (
      Arc::ptr_eq(&first.flights(), &second.flights()),
      Arc::ptr_eq(&first.flights(), &other.flights())
    ),
    (true, false)
  );
}

/// A shared document and two agent dirs whose auth.json links to it
/// (`~/.eukhe/auth.json` -> `~/.pi/agent/auth.json`).
struct Linked {
  _dirs: [tempfile::TempDir; 3],
  real: PathBuf,
  links: [PathBuf; 2],
}

fn linked_document() -> Linked {
  let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
  let real = dirs[0].path().join("auth.json");
  fs::write(&real, "{}").unwrap();
  let links = [1, 2].map(|i| dirs[i].path().join("auth.json"));
  for link in &links {
    std::os::unix::fs::symlink(&real, link).unwrap();
  }
  Linked {
    _dirs: dirs,
    real,
    links,
  }
}

#[test]
fn a_linked_auth_file_locks_the_real_file() {
  let Linked { _dirs, real, links } = linked_document();
  let link = &links[0];
  let backend = FileAuthStorageBackend::new(link);
  let mut seen = None;
  backend
    .with_lock(&mut |_| {
      seen = Some((
        eukhe_platform::lock_dir::LockDir::path_for(&real).is_dir(),
        eukhe_platform::lock_dir::LockDir::path_for(link).exists(),
      ));
      Ok(((), None))
    })
    .unwrap();
  assert_eq!(seen, Some((true, false)));
  let held = LockGuard::acquire(&real, STALE_AFTER).unwrap();
  let error = backend.with_lock(&mut |_| Ok(((), None))).unwrap_err();
  drop(held);
  assert!(
    error
      .to_string()
      .starts_with("Failed to acquire auth storage lock"),
    "{error}"
  );
}

#[test]
fn auth_files_linked_to_one_document_share_its_refresh_flights() {
  let Linked { _dirs, real, links } = linked_document();
  let first = FileAuthStorageBackend::new(&links[0]);
  let second = FileAuthStorageBackend::new(&links[1]);
  let own = FileAuthStorageBackend::new(&real);
  assert_eq!(
    (
      Arc::ptr_eq(&first.flights(), &second.flights()),
      Arc::ptr_eq(&first.flights(), &own.flights())
    ),
    (true, true)
  );
}

#[test]
fn auth_files_linked_to_one_document_take_turns_in_one_process() {
  let Linked { _dirs, links, .. } = linked_document();
  let [first, second] = links.map(FileAuthStorageBackend::new);
  let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
  let (entered, inside) = std::sync::mpsc::channel();
  let holder = std::thread::spawn({
    let done = Arc::clone(&done);
    move || {
      first
        .with_lock(&mut |_| {
          entered.send(()).unwrap();
          std::thread::sleep(std::time::Duration::from_millis(400));
          done.store(true, std::sync::atomic::Ordering::SeqCst);
          Ok(((), None))
        })
        .unwrap();
    }
  });
  inside.recv().unwrap();
  let mut after_first = None;
  let result = second.with_lock(&mut |_| {
    after_first = Some(done.load(std::sync::atomic::Ordering::SeqCst));
    Ok(((), None))
  });
  holder.join().unwrap();
  result.unwrap();
  assert_eq!(after_first, Some(true));
}

#[test]
fn file_backend_round_trip_and_modes() {
  let dir = tempfile::tempdir().unwrap();
  let backend = FileAuthStorageBackend::new(dir.path().join("auth.json"));
  backend
    .with_lock(&mut |current| {
      // The exclusive-create initializer writes exactly "{}".
      assert_eq!(current.as_deref(), Some("{}"));
      Ok((
        (),
        Some(r#"{ "local-inference": { "type": "api_key", "key": "sk" } }"#.to_string()),
      ))
    })
    .unwrap();
  let path = dir.path().join("auth.json");
  // Owner-only mode.
  assert_eq!(eukhe_platform::perms::file_mode(&path), Some(0o600));
  let data = parse_storage_data(Some(&fs::read_to_string(&path).unwrap())).unwrap();
  assert!(data.credential("local-inference").is_some());
}

/// Per-call-site served-path oracle: the auth save goes through the
/// real `with_lock` writer and takes exactly one fsync branch (a
/// credential lost to a crash forces a re-login), landing the exact
/// document bytes.
#[test]
fn auth_write_takes_exactly_one_fsync() {
  let dir = tempfile::tempdir().unwrap();
  let backend = FileAuthStorageBackend::new(dir.path().join("auth.json"));
  let document = r#"{ "local-inference": { "type": "api_key", "key": "sk" } }"#;
  let before = crate::resources::settings::storage::opt_in_fsync_calls();
  backend
    .with_lock(&mut |_| Ok(((), Some(document.to_string()))))
    .unwrap();
  assert_eq!(
    crate::resources::settings::storage::opt_in_fsync_calls(),
    before + 1,
    "the auth write must flush the temp file before the rename"
  );
  assert_eq!(
    fs::read_to_string(dir.path().join("auth.json")).unwrap(),
    document
  );
}

#[test]
fn parse_rejects_non_object() {
  assert!(parse_storage_data(Some("[1,2]")).is_err());
  assert_eq!(
    parse_storage_data(None).unwrap().keys(),
    Vec::<String>::new()
  );
}

#[test]
fn read_creates_the_document_like_with_lock() {
  let dir = tempfile::tempdir().unwrap();
  let backend = FileAuthStorageBackend::new(dir.path().join("auth.json"));
  assert_eq!(backend.read().unwrap().as_deref(), Some("{}"));
  assert!(dir.path().join("auth.json").is_file());
}

#[test]
fn read_hits_do_not_run_the_lock_protocol() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  let backend = FileAuthStorageBackend::new(&path);
  backend.read().unwrap();
  let backend2 = FileAuthStorageBackend::new(&path);
  assert_eq!(backend2.read().unwrap().as_deref(), Some("{}"));
  assert!(
    !eukhe_platform::lock_dir::LockDir::path_for(&path).exists(),
    "a read hit leaves no lock artifact"
  );
}

#[test]
fn read_sees_external_atomic_writes() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  let backend = FileAuthStorageBackend::new(&path);
  backend.read().unwrap();
  let temp = dir.path().join("external.tmp");
  fs::write(&temp, r#"{ "written": "externally" }"#).unwrap();
  fs::rename(&temp, &path).unwrap();
  assert_eq!(
    backend.read().unwrap().as_deref(),
    Some(r#"{ "written": "externally" }"#)
  );
}

#[test]
fn read_sees_external_in_place_writes() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  let backend = FileAuthStorageBackend::new(&path);
  backend.read().unwrap();
  // An in-place external write keeps the inode but changes the
  // mtime (and here the size too): the identity must not match.
  fs::write(&path, r#"{ "rewritten": "in place" }"#).unwrap();
  assert_eq!(
    backend.read().unwrap().as_deref(),
    Some(r#"{ "rewritten": "in place" }"#)
  );
}

#[test]
fn read_hits_serve_the_validated_copy_under_a_foreign_holder() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  let backend = FileAuthStorageBackend::new(&path);
  assert_eq!(backend.read().unwrap().as_deref(), Some("{}"));
  fs::create_dir(eukhe_platform::lock_dir::LockDir::path_for(&path)).unwrap();
  assert_eq!(backend.read().unwrap().as_deref(), Some("{}"));
  fs::remove_dir(eukhe_platform::lock_dir::LockDir::path_for(&path)).unwrap();
}

#[test]
fn a_read_miss_under_a_held_lock_serves_the_whole_document() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  let document = r#"{ "anthropic": { "type": "api_key", "key": "sk" } }"#;
  fs::write(&path, document).unwrap();
  let lock = eukhe_platform::lock_dir::LockDir::path_for(&fs::canonicalize(&path).unwrap());
  fs::create_dir(&lock).unwrap();
  let backend = FileAuthStorageBackend::new(&path);
  let whole = backend.read().map_err(|error| error.to_string());
  fs::write(&path, "").unwrap();
  let torn = backend.read().map_err(|error| error.to_string());
  fs::remove_dir(&lock).unwrap();
  assert_eq!(
    (whole, torn),
    (
      Ok(Some(document.to_string())),
      Err(format!(
        "Failed to acquire auth storage lock: Lock file is already being held: {}",
        lock.display()
      ))
    )
  );
}

#[test]
fn read_sees_this_process_with_lock_writes() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("auth.json");
  let backend = FileAuthStorageBackend::new(&path);
  backend.read().unwrap();
  backend
    .with_lock(&mut |current| {
      assert_eq!(current.as_deref(), Some("{}"));
      Ok(((), Some(r#"{ "written": "locally" }"#.to_string())))
    })
    .unwrap();
  assert_eq!(
    backend.read().unwrap().as_deref(),
    Some(r#"{ "written": "locally" }"#)
  );
}
