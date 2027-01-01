use super::*;
use crate::session_store::{read_session_info, session_file_name, SessionFile};
use serde_json::json;
use std::path::PathBuf;

fn temp_dir() -> PathBuf {
  let dir = std::env::temp_dir().join(format!("eukhe-daemon-scan-{}", uuid::Uuid::new_v4()));
  fs::create_dir_all(&dir).unwrap();
  dir
}

/// Write one valid session file with `message_count` user/assistant turns
/// and return its path. The rewrite stamps the filesystem mtime.
fn write_session(dir: &Path, cwd: &str, name: Option<&str>, message_count: usize) -> PathBuf {
  let mut session = SessionFile::create(cwd, None, 0);
  if let Some(name) = name {
    session.append_session_info(name);
  }
  for turn in 0..message_count {
    session.append_message(&json!({
        "role": "user", "content": format!("user {turn}"), "timestamp": (turn + 1) as u64
    }));
    session.append_message(&json!({
        "role": "assistant", "content": format!("assistant {turn}"),
        "provider": "p", "model": "m", "timestamp": (turn + 1) as u64
    }));
  }
  let path = dir.join(session_file_name(session.session_id()));
  session.set_path(path.clone());
  session.rewrite().unwrap();
  path
}

/// The scan this module replaced: sequential folds collected in
/// directory order, stable-sorted by mtime. The scan's oracle.
fn sequential_list_sessions(session_dir: &Path) -> Vec<SessionInfo> {
  let Ok(read) = fs::read_dir(session_dir) else {
    return Vec::new();
  };
  let mut infos: Vec<(SessionInfo, SystemTime)> = read
    .flatten()
    .map(|entry| entry.path())
    .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("jsonl"))
    .filter_map(|path| {
      let modified = fs::metadata(&path).and_then(|m| m.modified()).ok()?;
      read_session_info(&path).map(|info| (info, modified))
    })
    .collect();
  infos.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
  infos.into_iter().map(|(info, _)| info).collect()
}

#[test]
fn rows_match_the_sequential_fold_and_order() {
  let dir = temp_dir();
  write_session(&dir, "/repo/a", Some("alpha"), 3);
  write_session(&dir, "/repo/b", None, 1);
  write_session(&dir, "/repo/c", Some("gamma"), 12);
  let scanned = list_sessions(&dir).unwrap();
  assert_eq!(scanned, sequential_list_sessions(&dir));
  assert_eq!(scanned.len(), 3);
  assert_eq!(scanned[0].name.as_deref(), Some("gamma"));
}

#[test]
fn empty_dir_lists_nothing() {
  let dir = temp_dir();
  assert_eq!(list_sessions(&dir).unwrap().len(), 0);
}

#[test]
fn missing_dir_lists_nothing() {
  assert_eq!(list_sessions(&temp_dir().join("absent")).unwrap().len(), 0);
}

#[test]
fn skips_a_file_whose_first_parseable_line_is_not_the_session_header() {
  let dir = temp_dir();
  let mistyped = dir.join("mistyped.jsonl");
  let mut session = SessionFile::create("/repo/mistyped", None, 0);
  session.set_path(mistyped.clone());
  session.rewrite().unwrap();
  let header_line = fs::read_to_string(&mistyped).unwrap();
  fs::write(
    &mistyped,
    format!("{{\"type\":\"message\",\"id\":\"x1\"}}\n{header_line}"),
  )
  .unwrap();
  // An unparseable first line with no header anywhere is no skip
  // either: the fold decides and finds no row.
  let foreign = dir.join("foreign.jsonl");
  fs::write(&foreign, "not a session file at all\n").unwrap();
  assert_eq!(list_sessions(&dir).unwrap().len(), 0);
}

#[test]
fn still_lists_a_file_with_an_unparseable_first_line_and_a_later_header() {
  let dir = temp_dir();
  let path = write_session(&dir, "/repo/junk-first", None, 1);
  let content = fs::read_to_string(&path).unwrap();
  fs::write(&path, format!("not a session file at all\n{content}")).unwrap();
  let scanned = list_sessions(&dir).unwrap();
  assert_eq!(scanned, sequential_list_sessions(&dir));
  assert_eq!(scanned.len(), 1);
  assert_eq!(scanned[0].cwd, "/repo/junk-first");
}

#[test]
fn still_lists_a_file_with_a_leading_blank_line() {
  let dir = temp_dir();
  let path = write_session(&dir, "/repo/blank-first", Some("blank"), 1);
  let content = fs::read_to_string(&path).unwrap();
  fs::write(&path, format!("\n{content}")).unwrap();
  let scanned = list_sessions(&dir).unwrap();
  assert_eq!(scanned, sequential_list_sessions(&dir));
  assert_eq!(scanned.len(), 1);
  assert_eq!(scanned[0].name.as_deref(), Some("blank"));
}

#[test]
fn still_lists_a_file_with_an_over_long_header_line() {
  let dir = temp_dir();
  let long_cwd = format!("/repo/{}", "x".repeat(600));
  write_session(&dir, &long_cwd, Some("wide"), 1);
  let scanned = list_sessions(&dir).unwrap();
  assert_eq!(scanned.len(), 1);
  assert_eq!(
    scanned[0],
    read_session_info(&dir.join(session_file_name(&scanned[0].id))).unwrap()
  );
  assert_eq!(scanned[0].cwd, long_cwd);
}

#[test]
#[ignore = "wall-clock probe, not a correctness test: prints timings of a real sessions dir (EUKHE_ROSTER_BENCH_DIR)"]
fn roster_scan_wall_clock() {
  let dir = if let Some(dir) = std::env::var_os("EUKHE_ROSTER_BENCH_DIR") {
    PathBuf::from(dir)
  } else {
    Path::new(&std::env::var_os("HOME").unwrap_or_default()).join(".eukhe/sessions")
  };
  let warm = list_sessions(&dir).unwrap();
  eprintln!("roster_scan_wall_clock: {} rows (warm pass)", warm.len());
  for _ in 0..3 {
    let started = std::time::Instant::now();
    let infos = list_sessions(&dir).unwrap();
    eprintln!(
      "roster_scan_wall_clock: {} rows in {:?}",
      infos.len(),
      started.elapsed()
    );
  }
}

/// The streaming callback variant emits every row as its own file's
/// fold completes, newest first (the metadata pass precedes the
/// folds), with the scan's sorted-file index and total riding along
/// (TS `listSessionsFromDir`'s per-file `onSession`/`onProgress`).
#[test]
fn list_sessions_with_emits_rows_newest_first_with_scan_counts() {
  let dir = temp_dir();
  let base = SystemTime::now() - std::time::Duration::from_hours(1);
  let outside =
    |_, _, _: &SessionInfo| -> bool { panic!("an out-of-scope row reached the stream") };
  assert_eq!(
    list_sessions_with(&dir, Some("/other"), outside).unwrap(),
    (Vec::new(), 0)
  );
  for (index, name) in ["old row", "mid row", "new row"].iter().enumerate() {
    let path = write_session(&dir, "/repo/x", Some(name), 1);
    let file = fs::File::options().write(true).open(&path).unwrap();
    let modified = base + std::time::Duration::from_secs(60 * (index as u64 + 1));
    file
      .set_times(std::fs::FileTimes::new().set_modified(modified))
      .unwrap();
  }
  assert_eq!(
    list_sessions_with(&dir, Some("/other"), outside).unwrap(),
    (Vec::new(), 3)
  );
  let mut seen: Vec<(usize, usize, Option<String>)> = Vec::new();
  let (rows, total) = list_sessions_with(&dir, None, |index, total, info| {
    seen.push((index, total, info.name.clone()));
    true
  })
  .unwrap();
  assert_eq!(total, 3);
  assert_eq!(rows.len(), 3);
  assert_eq!(seen.len(), 3, "every row emitted as its fold completes");
  assert_eq!(
            seen[0],
            (0, 3, Some("new row".to_string())),
            "the newest row emits first with scan counts 1-of-3 (the entry anchor's row is frame #1): {seen:?}"
        );
  assert_eq!(
    seen.last().map(|(index, total, _)| (*index, *total)),
    Some((2, 3)),
    "the oldest row emits last: {seen:?}"
  );
  assert_eq!(
    seen
      .iter()
      .map(|(_, _, name)| name.clone())
      .collect::<Vec<_>>(),
    vec![
      Some("new row".to_string()),
      Some("mid row".to_string()),
      Some("old row".to_string()),
    ],
    "the emission order is newest first: {seen:?}"
  );
}

/// The callback's `false` stops the scan (the stream consumer is
/// gone): the rows folded so far return, the rest never fold.
#[test]
fn list_sessions_with_stops_when_the_consumer_stops() {
  let dir = temp_dir();
  write_session(&dir, "/repo/a", Some("first"), 1);
  write_session(&dir, "/repo/b", Some("second"), 1);
  write_session(&dir, "/repo/c", Some("third"), 1);
  let mut emitted = 0usize;
  let (rows, _) = list_sessions_with(&dir, None, |_, _, _| {
    emitted += 1;
    emitted < 2
  })
  .unwrap();
  assert_eq!(emitted, 2, "the scan stops at the consumer's false");
  assert_eq!(rows.len(), 1, "only the emitted row returns: {rows:?}");
}

#[test]
fn catalog_accounts_for_first_messages_across_rows() {
  let dir = temp_dir();
  let path = write_session(&dir, "/repo", None, 1);
  let mut info = read_session_info(&path).unwrap();
  info.first_message = "a".repeat(8192);
  let mut budget = CatalogBudget(16 * 1024);
  budget.charge(&info).unwrap();
  assert!(budget
    .charge(&info)
    .unwrap_err()
    .to_string()
    .contains("resume by path"));
}

#[tokio::test]
async fn cached_rows_track_sidecar_damage_and_recovery_without_a_new_commit() {
  use crate::durable_test_support::{ask, cx, Fixture, SESSION_ID};
  use crate::worker::durable_host::meta::set_session_name;

  let fixture = Fixture::new();
  let session = fixture.open(SESSION_ID).await;
  ask(&fixture, session.root(), "first message", "saved answer").await;
  set_session_name(session.harness(), Some("stored".to_owned()), cx())
    .await
    .expect("name");
  session.close(cx()).await.expect("close");
  let dir = fixture.storage_dir(SESSION_ID);
  let row = read_durable_session_info(&dir, cx())
    .await
    .expect("saved row");
  assert_eq!(row.name.as_deref(), Some("stored"));
  assert_eq!(row.first_message, "first message");
  let sidecar = fs::read_dir(&dir)
    .expect("storage")
    .map(|entry| entry.expect("entry").path())
    .find(|path| {
      path.extension().is_some_and(|ext| ext == "jsonl")
        && path
          .file_name()
          .and_then(|name| name.to_str())
          .is_some_and(|name| name.starts_with("doc-"))
    })
    .expect("document");
  let saved = fs::read(&sidecar).expect("saved sidecar");
  fs::write(&sidecar, b"damaged\n").expect("damage sidecar");
  assert_eq!(read_durable_session_info(&dir, cx()).await, None);
  assert_eq!(fs::read(&sidecar).expect("unmodified"), b"damaged\n");
  fs::write(sidecar, saved).expect("restore");
  assert_eq!(read_durable_session_info(&dir, cx()).await, Some(row));
}
