use super::*;

fn temp_path(name: &str) -> std::path::PathBuf {
  let dir = std::env::temp_dir().join(format!("eukhe-daemon-journal-{}", uuid::Uuid::new_v4()));
  fs::create_dir_all(&dir).unwrap();
  dir.join(name)
}

#[test]
fn worker_journal_keeps_latest_per_session() {
  let path = temp_path("worker.recovery.jsonl");
  let mut journal = WorkerRecoveryJournal::open(&path).unwrap();
  journal
    .record("s1", "sess1", Some("/a.jsonl"), true, "prompt")
    .unwrap();
  journal.record("s2", "sess2", None, false, "ready").unwrap();
  journal
    .record("s1", "sess1", Some("/a.jsonl"), false, "idle")
    .unwrap();
  let latest = WorkerRecoveryJournal::read_latest(&path).unwrap();
  assert_eq!(latest.len(), 2);
  let s1 = latest.iter().find(|r| r.active_session_id == "s1").unwrap();
  assert!(!s1.busy);
  let _ = fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn worker_journal_interrupted_evidence_tracks_latest_busy() {
  let path = temp_path("interrupted.recovery.jsonl");
  let mut journal = WorkerRecoveryJournal::open(&path).unwrap();
  // Idle sessions prove nothing: no interrupted work to revive.
  journal
    .record("s1", "sess1", None, false, "shutdown")
    .unwrap();
  journal.record("s2", "sess2", None, false, "ready").unwrap();
  assert!(!WorkerRecoveryJournal::read_interrupted(&path));
  // One busy session is durable evidence of interrupted work.
  journal
    .record("s2", "sess2", Some("/b.jsonl"), true, "create")
    .unwrap();
  assert!(WorkerRecoveryJournal::read_interrupted(&path));
  // The latest record per session decides: s2 settles back to idle.
  journal
    .record("s2", "sess2", None, false, "shutdown")
    .unwrap();
  assert!(!WorkerRecoveryJournal::read_interrupted(&path));
  let _ = fs::remove_dir_all(path.parent().unwrap());
}

/// TS parity oracle: a single session's settle compacts (the post-
/// insert all-idle check). The OLD pre-insert check let the session's
/// own busy admission record block the compaction, so a single-session
/// journal grew append-only forever; TS compacts at every changed-idle
/// record and so does the port now.
#[test]
fn worker_journal_settle_compacts_single_session() {
  let path = temp_path("settle-compacts.recovery.jsonl");
  let mut journal = WorkerRecoveryJournal::open(&path).unwrap();
  journal
    .record("s1", "sess1", Some("/a.jsonl"), true, "prompt_accepted")
    .unwrap();
  journal
    .record("s1", "sess1", Some("/a.jsonl"), false, "turn_end")
    .unwrap();
  assert_eq!(
    fs::read_to_string(&path).unwrap().lines().count(),
    1,
    "the first settle compacted to the latest record"
  );
  journal
    .record("s1", "sess1", Some("/a.jsonl"), true, "prompt_accepted")
    .unwrap();
  assert_eq!(
    fs::read_to_string(&path).unwrap().lines().count(),
    2,
    "the second admission grows the compacted file"
  );
  journal
    .record("s1", "sess1", Some("/a.jsonl"), false, "turn_end")
    .unwrap();
  // The settle compacted: the file holds exactly the latest record.
  let content = fs::read_to_string(&path).unwrap();
  let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
  assert_eq!(lines.len(), 1, "the settle compacts to the latest record");
  let record: Value = serde_json::from_str(lines[0]).unwrap();
  assert_eq!(record["busy"], false);
  assert_eq!(record["operation"], "turn_end");
  // The compacted journal replays the same latest state.
  let reopened = WorkerRecoveryJournal::open(&path).unwrap();
  let latest = reopened.get_latest();
  assert_eq!(latest.len(), 1);
  assert!(!latest[0].busy);
  assert!(!WorkerRecoveryJournal::read_interrupted(&path));
  let _ = fs::remove_dir_all(path.parent().unwrap());
}

/// An unchanged verdict appends nothing and never compacts (TS
/// `record` early-returns before its compaction check).
#[test]
fn worker_journal_unchanged_verdict_does_not_compact() {
  let path = temp_path("unchanged-nocompact.recovery.jsonl");
  let mut journal = WorkerRecoveryJournal::open(&path).unwrap();
  journal
    .record("s1", "sess1", None, true, "run_started")
    .unwrap();
  journal
    .record("s1", "sess1", None, false, "run_ended")
    .unwrap();
  let lines_after_settle = fs::read_to_string(&path).unwrap().lines().count();
  journal
    .record("s1", "sess1", None, false, "run_ended")
    .unwrap();
  let lines_after_unchanged = fs::read_to_string(&path).unwrap().lines().count();
  assert_eq!(lines_after_unchanged, lines_after_settle);
  let _ = fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn worker_journal_missing_or_unreadable_file_is_not_interrupted() {
  let path = temp_path("missing.recovery.jsonl");
  // No journal: no evidence, so no revival on uncertainty.
  assert!(!WorkerRecoveryJournal::read_interrupted(&path));
  std::fs::write(&path, "not json").unwrap();
  assert!(!WorkerRecoveryJournal::read_interrupted(&path));
  let _ = fs::remove_dir_all(path.parent().unwrap());
}

/// A worker's failure record is busy revival evidence that carries its
/// typed cause, and the next record for the session (the revived
/// worker's `create`) supersedes it.
#[test]
fn worker_journal_failure_record_is_busy_and_typed() {
  let path = temp_path("failure.recovery.jsonl");
  let mut journal = WorkerRecoveryJournal::open(&path).unwrap();
  let failure = WorkerFailure::HarnessFailed {
    error: "disk gone".to_string(),
  };
  journal
    .record_failure("s1", "sess1", Some("/a"), failure.clone())
    .unwrap();
  assert!(WorkerRecoveryJournal::read_interrupted(&path));
  assert_eq!(WorkerRecoveryJournal::read_failure(&path), Some(failure));
  journal
    .record("s1", "sess1", Some("/a"), true, "create")
    .unwrap();
  assert_eq!(WorkerRecoveryJournal::read_failure(&path), None);
  let _ = fs::remove_dir_all(path.parent().unwrap());
}
