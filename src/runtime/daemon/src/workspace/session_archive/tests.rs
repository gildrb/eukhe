use super::*;
use std::collections::HashSet;

fn candidate(id: &str, days_ago: u64, protected: bool, now: SystemTime) -> SweepCandidate {
  SweepCandidate {
    path: PathBuf::from(format!("/sessions/{id}.jsonl")),
    session_id: id.to_string(),
    modified: now - Duration::from_secs(days_ago * 24 * 60 * 60),
    protected,
  }
}

fn policy(age: Option<u64>, max_sessions: Option<usize>) -> SessionArchivePolicy {
  SessionArchivePolicy {
    max_age_days: age,
    max_sessions,
  }
}

#[test]
fn age_rule_archives_at_and_past_the_boundary() {
  let now = SystemTime::now();
  let candidates = [
    candidate("fresh", 0, false, now),
    candidate("edge", 30, false, now),
    candidate("old", 31, false, now),
  ];
  let doomed = plan_archive(&candidates, &policy(Some(30), None), now);
  let ids: Vec<&str> = doomed.iter().map(|c| c.session_id.as_str()).collect();
  // The boundary is inclusive: 30 days untouched is archival;
  // the plan reports oldest first.
  assert_eq!(ids, vec!["old", "edge"]);
}

#[test]
fn age_rule_off_archives_nothing() {
  let now = SystemTime::now();
  let candidates = [candidate("ancient", 400, false, now)];
  let doomed = plan_archive(&candidates, &policy(None, None), now);
  assert_eq!(doomed.len(), 0);
}

#[test]
fn count_rule_keeps_the_newest_cap_and_spares_protected() {
  let now = SystemTime::now();
  let candidates = [
    candidate("a", 1, false, now),
    candidate("b", 2, false, now),
    candidate("c", 3, false, now),
    candidate("protected-old", 9, true, now),
  ];
  let doomed = plan_archive(&candidates, &policy(None, Some(2)), now);
  let ids: Vec<&str> = doomed.iter().map(|c| c.session_id.as_str()).collect();
  assert_eq!(ids, vec!["c"]);
  // The protected file beyond the cap stays too: it ranks into the
  // doomed set but the plan spares it.
  let candidates = [
    candidate("a", 1, false, now),
    candidate("b", 2, false, now),
    candidate("c", 3, false, now),
    candidate("protected-oldest", 4, true, now),
  ];
  let doomed = plan_archive(&candidates, &policy(None, Some(2)), now);
  let ids: Vec<&str> = doomed.iter().map(|c| c.session_id.as_str()).collect();
  assert_eq!(ids, vec!["c"]);
}

#[test]
fn count_rule_under_the_cap_archives_nothing() {
  let now = SystemTime::now();
  let candidates = [
    candidate("a", 100, false, now),
    candidate("b", 200, false, now),
  ];
  let doomed = plan_archive(&candidates, &policy(None, Some(5)), now);
  assert_eq!(doomed.len(), 0);
}

#[test]
fn both_rules_union_without_duplicates() {
  let now = SystemTime::now();
  // "old" hits the age rule; "b" is beyond the count cap but not
  // aged. Both go, oldest first.
  let candidates = [
    candidate("a", 0, false, now),
    candidate("b", 29, false, now),
    candidate("old", 31, false, now),
  ];
  let doomed = plan_archive(&candidates, &policy(Some(30), Some(1)), now);
  let ids: Vec<&str> = doomed.iter().map(|c| c.session_id.as_str()).collect();
  assert_eq!(ids, vec!["old", "b"]);
}

#[test]
fn sweep_moves_doomed_sessions_and_keeps_the_rest() {
  let dir = tempfile::tempdir().expect("temp dir");
  let sessions = dir.path().join("sessions");
  let archive = dir.path().join("archive");
  fs::create_dir_all(&sessions).expect("sessions dir");
  let fresh = write_session(&sessions, "11111111-1111-1111-1111-111111111111");
  let old = write_session(&sessions, "22222222-2222-2222-2222-222222222222");
  set_mtime_days_ago(&old, 40);
  // A malformed jsonl file is not a session: never moved.
  fs::write(sessions.join("junk.jsonl"), "not a session").expect("junk");

  let doomed = sweep_sessions(
    &sessions,
    &archive,
    &HashSet::new(),
    &policy(Some(30), None),
    SystemTime::now(),
  )
  .expect("sweep");
  assert_eq!(doomed, vec!["22222222-2222-2222-2222-222222222222"]);
  assert!(fresh.is_file(), "fresh session stays");
  assert!(sessions.join("junk.jsonl").is_file(), "junk stays");
  let archived_file = archive.join(session_file_name("22222222-2222-2222-2222-222222222222"));
  assert!(archived_file.is_file(), "aged session archived");
  assert!(!old.is_file(), "aged session left the sessions dir");
}

#[test]
fn sweep_with_both_rules_off_is_a_noop() {
  let dir = tempfile::tempdir().expect("temp dir");
  let sessions = dir.path().join("sessions");
  fs::create_dir_all(&sessions).expect("sessions dir");
  let old = write_session(&sessions, "33333333-3333-3333-3333-333333333333");
  set_mtime_days_ago(&old, 400);
  let doomed = sweep_sessions(
    &sessions,
    &dir.path().join("archive"),
    &HashSet::new(),
    &policy(None, None),
    SystemTime::now(),
  )
  .expect("sweep");
  assert_eq!(doomed.len(), 0);
  assert!(old.is_file());
}

#[test]
fn restore_round_trips_an_archived_session() {
  let dir = tempfile::tempdir().expect("temp dir");
  let sessions = dir.path().join("sessions");
  let archive = dir.path().join("archive");
  fs::create_dir_all(&archive).expect("archive dir");
  let id = "44444444-4444-4444-4444-444444444444";
  let archived = write_session(&archive, id);
  let restored = restore_session(&archive, &sessions, id).expect("restore");
  assert!(restored.is_file());
  assert!(sessions.join(session_file_name(id)).is_file());
  assert!(!archived.is_file(), "left the archive");
  // Restoring again misses: the file is live again.
  assert!(restore_session(&archive, &sessions, id).is_err());
  // A missing id is a typed miss.
  assert!(restore_session(&archive, &sessions, "missing").is_err());
}

#[test]
fn a_durable_storage_archives_with_its_imported_file_and_restores() {
  let dir = tempfile::tempdir().expect("temp dir");
  let sessions = dir.path().join("sessions");
  let archive = dir.path().join("archive");
  let id = "55555555-5555-5555-5555-555555555555";
  // A durable storage plus the legacy file it was imported from.
  let storage = sessions.join(id);
  fs::create_dir_all(&storage).expect("storage dir");
  fs::write(storage.join("main.jsonl"), "{}\n").expect("commit log");
  let legacy = write_session(&sessions, id);
  set_mtime_days_ago(&storage.join("main.jsonl"), 40);
  // The imported file is the storage's: one candidate, the storage.
  let doomed = sweep_sessions(
    &sessions,
    &archive,
    &HashSet::new(),
    &policy(Some(30), None),
    SystemTime::now(),
  )
  .expect("sweep");
  assert_eq!(doomed, vec![id]);
  assert!(
    archive.join(id).join("main.jsonl").is_file(),
    "storage archived"
  );
  assert!(
    archive.join(session_file_name(id)).is_file(),
    "import source archived"
  );
  assert!(
    !storage.exists() && !legacy.exists(),
    "both left the sessions dir"
  );

  let restored = restore_session(&archive, &sessions, id).expect("restore");
  assert_eq!(restored, storage);
  assert!(storage.join("main.jsonl").is_file() && legacy.is_file());
  assert!(!archive.join(id).exists(), "left the archive");
}

#[test]
fn a_header_id_that_is_not_one_path_component_never_drives_a_move() {
  let dir = tempfile::tempdir().expect("temp dir");
  let sessions = dir.path().join("sessions");
  // The archive sits one level deeper than the sessions dir, so an
  // id climbing out of one lands somewhere else than the other.
  let agent = dir.path().join("agent");
  let archive = agent.join("archive");
  fs::create_dir_all(&sessions).expect("sessions dir");
  fs::create_dir_all(&archive).expect("archive dir");
  let mut crafted = Vec::new();
  for (file, id) in [("climb.jsonl", "../escaped"), ("nul.jsonl", "a\0b")] {
    let path = sessions.join(file);
    let header = serde_json::json!({
        "type": "session",
        "id": id,
        "cwd": "/work",
        "timestamp": "2026-01-01T00:00:00.000Z",
    });
    fs::write(&path, format!("{header}\n")).expect("crafted session");
    set_mtime_days_ago(&path, 40);
    crafted.push(path);
  }
  let doomed = sweep_sessions(
    &sessions,
    &archive,
    &HashSet::new(),
    &policy(Some(30), None),
    SystemTime::now(),
  )
  .expect("sweep");
  assert_eq!(doomed, Vec::<String>::new());
  assert!(crafted.iter().all(|path| path.is_file()), "nothing moved");
  assert!(!agent.join("escaped.jsonl").exists());

  let outside = agent.join("outside.jsonl");
  fs::copy(&crafted[0], &outside).expect("outside file");
  let error = restore_session(&archive, &sessions, "../outside").expect_err("refused");
  assert_eq!(error.to_string(), r#"invalid session id "../outside""#);
  assert!(outside.is_file(), "the outside file stays put");
  assert!(!dir.path().join("outside.jsonl").exists());
}

#[test]
fn retention_keeps_blocked_imports_and_protects_the_destination_twin() -> Result<()> {
  let root = tempfile::tempdir()?;
  let sessions = root.path().join("sessions");
  let archive = root.path().join("archive");
  fs::create_dir_all(&sessions)?;
  fs::create_dir_all(&archive)?;
  let id = "77777777-7777-7777-7777-777777777777";
  let legacy = write_session(&sessions, id);
  set_mtime_days_ago(&legacy, 40);
  let target = sessions.join(id);
  fs::create_dir(&target)?;
  let sweep = || {
    sweep_sessions(
      &sessions,
      &archive,
      &HashSet::new(),
      &policy(Some(30), None),
      SystemTime::now(),
    )
  };
  assert_eq!(sweep()?, [] as [String; 0]);
  assert!(legacy.is_file());
  fs::remove_dir(&target)?;
  let existing = archive.join(id);
  fs::create_dir(&existing)?;
  fs::write(existing.join("main.jsonl"), "{}\n")?;
  assert_eq!(sweep()?, [] as [String; 0]);
  assert!(legacy.is_file());
  assert!(!archive.join(session_file_name(id)).exists());
  Ok(())
}

/// A minimal valid session file: the `session` header line carries the
/// id, and the file name matches it (the sessions-dir layout).
fn write_session(dir: &Path, id: &str) -> PathBuf {
  let path = dir.join(session_file_name(id));
  let header = serde_json::json!({
      "type": "session",
      "id": id,
      "cwd": "/work",
      "timestamp": "2026-01-01T00:00:00.000Z",
  });
  fs::write(&path, format!("{header}\n")).expect("write session");
  path
}

fn set_mtime_days_ago(path: &Path, days: u64) {
  let mtime = filetime::FileTime::from_unix_time((days * 24 * 60 * 60) as i64, 0);
  filetime::set_file_mtime(path, mtime).expect("set mtime");
}
