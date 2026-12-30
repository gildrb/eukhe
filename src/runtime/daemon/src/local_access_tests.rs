use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use eukhe_bend::rules::fsmode::{made_mode, Made};

use crate::platform::{prepare_socket_dir, SocketDir};
use crate::workspace::session_cwd::{session_cwd, CwdError};

#[test]
fn the_socket_dir_check_reads_the_dir_it_judges() {
  let home = tempfile::tempdir().unwrap();
  let dir = |name: &str, mode: u32| {
    let path = home.path().join(name);
    std::fs::create_dir(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path
  };
  let missing = home.path().join("run").join("sockets");
  let open = dir("open", 0o755);
  let writable = dir("writable", 0o720);
  let private = dir("private", 0o700);
  let link = home.path().join("link");
  std::os::unix::fs::symlink(&private, &link).unwrap();
  let file = home.path().join("file");
  std::fs::write(&file, "").unwrap();
  let refusal = |path: &Path| prepare_socket_dir(path).unwrap_err().to_string();
  assert_eq!(
    (
      prepare_socket_dir(&missing).unwrap(),
      std::fs::metadata(&missing).unwrap().mode() & 0o777,
      prepare_socket_dir(&open).unwrap(),
    ),
    (SocketDir::Created, 0o700, SocketDir::Used)
  );
  assert!(prepare_socket_dir(&writable).is_ok());
  assert_eq!(
    std::fs::metadata(&writable).unwrap().mode() & 0o777,
    0o700,
    "the repair stripped the group write bit"
  );
  assert!(refusal(&link).contains("is a symbolic link"));
  assert!(refusal(&file).contains("is not a directory"));
  if eukhe_platform::access::current_uid() != 0 {
    assert!(refusal(Path::new("/")).contains("is owned by uid 0"));
  }
}

#[test]
fn a_group_readable_socket_dir_is_used_and_a_group_writable_one_refused() {
  let home = tempfile::tempdir().unwrap();
  let dir = |name: &str, mode: u32| {
    let path = home.path().join(name);
    std::fs::create_dir(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path.join("daemon.sock")
  };
  let readable = dir("readable", 0o750);
  let writable = dir("writable", 0o770);
  assert!(crate::platform::check_daemon_socket_dir(&readable).is_ok());
  assert!(crate::platform::check_daemon_socket_dir(&writable).is_ok());
  let dir_mode = std::fs::metadata(writable.parent().expect("the dir"))
    .expect("the dir")
    .permissions()
    .mode()
    & 0o777;
  assert_eq!(dir_mode, 0o750, "the repair stripped the group write bit");
}

#[test]
fn the_cwd_check_reads_the_path_it_judges() {
  let home = tempfile::tempdir().unwrap();
  let missing = home.path().join("missing");
  let file = home.path().join("file");
  std::fs::write(&file, "").unwrap();
  let text = |path: &Path| path.display().to_string();
  assert_eq!(
    [
      session_cwd(None),
      session_cwd(Some("")),
      session_cwd(Some(&text(&missing))),
      session_cwd(Some(&text(&file))),
      session_cwd(Some(&text(home.path()))),
    ],
    [
      Err(CwdError::Missing),
      Err(CwdError::Missing),
      Err(CwdError::Gone(missing.clone())),
      Err(CwdError::NotADirectory(file.clone())),
      Ok(home.path().to_path_buf()),
    ]
  );
}

fn walk(root: &Path) -> Vec<PathBuf> {
  let mut found = vec![root.to_path_buf()];
  let mut pending = vec![root.to_path_buf()];
  while let Some(dir) = pending.pop() {
    for entry in std::fs::read_dir(&dir).unwrap() {
      let path = entry.unwrap().path();
      if std::fs::symlink_metadata(&path).unwrap().is_dir() {
        pending.push(path.clone());
      }
      found.push(path);
    }
  }
  found.sort();
  found
}

fn off_mode(root: &Path) -> Vec<(PathBuf, u32)> {
  let (dir_mode, file_mode) = (made_mode(Made::Dir), made_mode(Made::File));
  walk(root)
    .into_iter()
    .filter_map(|path| {
      let found = std::fs::symlink_metadata(&path).unwrap();
      let mode = found.mode() & 0o777;
      let want = if found.is_dir() { dir_mode } else { file_mode };
      (mode != want).then_some((path, mode))
    })
    .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_creation_path_makes_the_core_modes() {
  let home = tempfile::tempdir().unwrap();
  let agent = home.path().join("agent");
  crate::paths::ensure_dir(&agent.join("sessions")).unwrap();
  prepare_socket_dir(&home.path().join("run").join("eukhe-sockets")).unwrap();

  let auth_agent = home.path().join("auth-agent");
  eukhe_core::providers::auth::AuthStorage::create(&auth_agent)
    .set(
      "faux",
      eukhe_core::providers::auth::AuthCredential::ApiKey {
        key: "sk-local".to_string(),
      },
    )
    .expect("the auth store writes");

  let (worker_dir, _worker) =
    crate::durable_test_support::created_worker("local-access", serde_json::json!([])).await;
  let mut legacy = crate::session_store::SessionFile::create("/work", None, 0);
  legacy.append_message(&serde_json::json!({
      "role": "user", "content": "hi", "timestamp": 1u64
  }));
  let legacy_path = home.path().join("legacy.jsonl");
  legacy.set_path(legacy_path.clone());
  legacy.rewrite().unwrap();
  let store = home.path().join("store");
  let imported = store.join("sessions").join("imported");
  let cx = eukhe_chord::context::BACKGROUND_CONTEXT.clone();
  eukhe_core::storage::import_legacy_session(&legacy_path, &imported, &cx)
    .await
    .unwrap();
  eukhe_core::storage::fork_session(
    &eukhe_core::storage::SessionLocation::Durable(imported),
    eukhe_core::storage::ForkPoint::Latest,
    /*cwd*/ None,
    &store.join("sessions").join("forked"),
    &cx,
  )
  .await
  .unwrap();

  let roots = [
    agent,
    home.path().join("run"),
    auth_agent,
    worker_dir.path().join("agent"),
    store,
  ];
  let off: Vec<(PathBuf, u32)> = roots.iter().flat_map(|root| off_mode(root)).collect();
  assert_eq!(off, []);
}
