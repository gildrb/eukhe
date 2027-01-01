use super::*;
use crate::durable_test_support::{cx, Fixture, SESSION_ID};

const MAIN_FILE: &str = "main.jsonl";

/// A closed durable session of the fixture.
async fn saved_session(fixture: &Fixture) -> PathBuf {
  let session = fixture.open(SESSION_ID).await;
  session.close(cx()).await.expect("close");
  fixture.storage_dir(SESSION_ID)
}

/// An offline rename writes the name document of the storage; the
/// read-only view reads it back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn renames_a_durable_storage() {
  let fixture = Fixture::new();
  let dir = saved_session(&fixture).await;
  assert_eq!(
    read_saved_session(&dir, cx()).await,
    Some(SavedSessionInfo {
      id: SESSION_ID.to_owned(),
      name: None,
      role: None,
    })
  );
  rename_saved_session_storage(&dir, "renamed", &fixture.agent_dir, cx())
    .await
    .expect("rename");
  let info = read_saved_session(&dir, cx()).await.expect("saved");
  assert_eq!(info.name.as_deref(), Some("renamed"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rename_never_replaces_a_blocked_legacy_twin() -> anyhow::Result<()> {
  let fixture = Fixture::new();
  let dir = fixture.storage_dir(SESSION_ID);
  std::fs::create_dir(&dir)?;
  let file = dir.with_added_extension("jsonl");
  let header = json!({
    "type": "session", "version": 3, "id": SESSION_ID, "cwd": fixture.cwd,
    "timestamp": "2026-01-01T00:00:00.000Z",
  });
  let history = format!("{header}\n");
  std::fs::write(&file, &history)?;
  let marker = dir.join(MAIN_FILE);
  std::fs::write(&marker, "")?;
  let rows = crate::workspace::session_scan::list_sessions(&fixture.sessions)?;
  assert_eq!(rows.len(), 1);
  assert_eq!(rows[0].path, file);
  for path in [&file, &dir] {
    let result = rename_saved_session_storage(path, "renamed", &fixture.agent_dir, cx()).await;
    assert!(matches!(
      result
        .as_ref()
        .err()
        .and_then(|error| error.downcast_ref::<eukhe_core::session::OpenError>()),
      Some(eukhe_core::session::OpenError::Import {
        source: eukhe_core::storage::ImportError::AlreadyExists { .. },
        ..
      })
    ));
  }
  assert_eq!(std::fs::read_to_string(&file)?, history);
  assert_eq!(std::fs::read(&marker)?, b"");
  std::fs::remove_file(marker)?;
  std::fs::remove_dir(&dir)?;
  rename_saved_session_storage(&dir, "renamed", &fixture.agent_dir, cx()).await?;
  assert_eq!(
    read_saved_session(&file, cx())
      .await
      .and_then(|info| info.name)
      .as_deref(),
    Some("renamed")
  );
  Ok(())
}

/// Offline writes need the session lease: a session another owner
/// holds is neither renamed nor deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refuses_writes_while_the_lease_is_held() {
  let fixture = Fixture::new();
  let dir = saved_session(&fixture).await;
  let held =
    crate::lease::acquire_runtime_session_lease(&dir, &fixture.agent_dir).expect("hold the lease");
  let renamed = rename_saved_session_storage(&dir, "x", &fixture.agent_dir, cx()).await;
  assert!(renamed.is_err(), "{renamed:?}");
  let deleted = delete_saved_session_storage(&dir, &fixture.agent_dir, &|_| {}).await;
  assert_eq!(deleted["ok"], false, "{deleted}");
  assert!(dir.is_dir());
  drop(held);
  let deleted = delete_saved_session_storage(&dir, &fixture.agent_dir, &|_| {}).await;
  assert_eq!(deleted["ok"], true, "{deleted}");
  assert!(!dir.exists());
}

/// The socket's `sessionPath` must name a saved session: a storage
/// outside the sessions dir (directly or through `..`) is neither
/// renamed nor deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refuses_paths_outside_the_sessions_dir() {
  let fixture = Fixture::new();
  let outside = fixture.agent_dir.join("outside");
  std::fs::create_dir_all(&outside).expect("outside dir");
  std::fs::write(outside.join(MAIN_FILE), "{}\n").expect("commit log");
  for path in [outside.clone(), fixture.sessions.join("..").join("outside")] {
    let renamed = rename_saved_session_storage(&path, "x", &fixture.agent_dir, cx())
      .await
      .expect_err("refused");
    let error = format!(
      "Session path is outside the sessions directory: {}",
      path.display()
    );
    assert_eq!(renamed.to_string(), error);
    let deleted = delete_saved_session_storage(&path, &fixture.agent_dir, &|_| {}).await;
    assert_eq!(deleted, json!({ "ok": false, "error": error }));
    assert!(outside.join(MAIN_FILE).is_file(), "{}", path.display());
  }
}

/// A legacy file is imported by its rename (the name has no legacy
/// form the import carries); its header still answers the role, and
/// the delete removes both the storage and the file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn renames_and_deletes_a_legacy_file() {
  let fixture = Fixture::new();
  let legacy = fixture.sessions.join(format!("{SESSION_ID}.jsonl"));
  std::fs::write(
    &legacy,
    format!(
      "{}\n",
      json!({
          "type": "session",
          "id": SESSION_ID,
          "timestamp": "2026-09-21T00:00:00.000Z",
          "cwd": fixture.cwd.to_string_lossy(),
      })
    ),
  )
  .unwrap();
  rename_saved_session_storage(&legacy, "imported", &fixture.agent_dir, cx())
    .await
    .expect("rename");
  let storage = fixture.storage_dir(SESSION_ID);
  assert!(storage.join(MAIN_FILE).is_file());
  let info = read_saved_session(&legacy, cx()).await.expect("saved");
  assert_eq!(info.name.as_deref(), Some("imported"));
  assert_eq!(
    info.role,
    Some(SavedRole {
      rlm_depth: 0,
      parent_session_path: None
    })
  );
  let removed = std::sync::Mutex::new(Vec::new());
  let deleted = delete_saved_session_storage(&legacy, &fixture.agent_dir, &|path| {
    removed
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .push(path.to_path_buf());
  })
  .await;
  assert_eq!(deleted["ok"], true, "{deleted}");
  assert!(!storage.exists() && !legacy.exists());
  assert_eq!(
    *removed
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner),
    vec![legacy.clone()]
  );
  assert!(read_saved_session(&legacy, cx()).await.is_none());
}

/// A durable storage's delete takes its legacy import twin and the
/// twin's sidecars along: a twin left behind lists in the roster and
/// re-imports on open once the storage directory is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_a_storage_removes_its_legacy_twin_and_sidecars() {
  let fixture = Fixture::new();
  let dir = saved_session(&fixture).await;
  let legacy = fixture.sessions.join(format!("{SESSION_ID}.jsonl"));
  std::fs::write(
    &legacy,
    format!(
      "{}\n",
      json!({
          "type": "session",
          "id": SESSION_ID,
          "timestamp": "2026-09-21T00:00:00.000Z",
          "cwd": fixture.cwd.to_string_lossy(),
      })
    ),
  )
  .unwrap();
  for extension in LEGACY_SIDECAR_EXTENSIONS {
    std::fs::write(legacy.with_extension(extension), "{}").unwrap();
  }
  let roster_ids = || {
    crate::workspace::session_scan::list_sessions(&fixture.sessions)
      .unwrap()
      .into_iter()
      .map(|info| (info.id, info.path))
      .collect::<Vec<_>>()
  };
  // Both forms present: the storage is the one row.
  assert_eq!(roster_ids(), vec![(SESSION_ID.to_owned(), dir.clone())]);
  let deleted = delete_saved_session_storage(&dir, &fixture.agent_dir, &|_| {}).await;
  assert_eq!(deleted["ok"], true, "{deleted}");
  let left = std::fs::read_dir(&fixture.sessions)
    .unwrap()
    .map(|entry| entry.unwrap().file_name())
    .collect::<Vec<_>>();
  assert_eq!(left, Vec::<std::ffi::OsString>::new());
  assert_eq!(roster_ids(), Vec::new());
}
