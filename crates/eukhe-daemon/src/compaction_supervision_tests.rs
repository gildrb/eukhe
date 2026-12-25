use super::*;

fn supervision_with_run(reason: CompactionReason) -> CompactionSupervision {
  let supervision = CompactionSupervision::default();
  supervision.arm("session-a", reason);
  supervision
}

/// The token lifecycle: arm on start, clear on end, nothing terminal.
#[test]
fn armed_run_settles_on_its_own_end() {
  let supervision = supervision_with_run(CompactionReason::Manual);
  let epoch = supervision.request_abort().expect("armed run");
  supervision.observe_end();
  assert_eq!(supervision.declare_terminal_if_unresolved(epoch), None);
}

/// The wedged case: armed, aborted, no end within the grace — the
/// declaration carries the wire identity and reason.
#[test]
fn unresolved_abort_declares_terminal() {
  let supervision = supervision_with_run(CompactionReason::Threshold);
  let epoch = supervision.request_abort().expect("armed run");
  assert_eq!(
    supervision.declare_terminal_if_unresolved(epoch),
    Some(TerminalCompaction {
      active_session_id: "session-a".to_string(),
      reason: CompactionReason::Threshold,
    })
  );
  // Terminal is one-shot: a late second watch must not redeclare.
  assert_eq!(supervision.declare_terminal_if_unresolved(epoch), None);
}

/// A second run after the first abort owns a fresh epoch: the first
/// watch task never declares the newer run terminal.
#[test]
fn a_newer_run_escapes_an_older_watch() {
  let supervision = supervision_with_run(CompactionReason::Manual);
  let first = supervision.request_abort().expect("armed run");
  supervision.arm("session-a", CompactionReason::Threshold);
  let second = supervision.request_abort().expect("re-armed run");
  assert_ne!(first, second);
  assert_eq!(supervision.declare_terminal_if_unresolved(first), None);
  assert_eq!(
    supervision
      .declare_terminal_if_unresolved(second)
      .map(|declared| declared.reason),
    Some(CompactionReason::Threshold)
  );
}

/// An abort with no armed run is the TS silent no-op.
#[test]
fn abort_without_a_run_supervises_nothing() {
  let supervision = CompactionSupervision::default();
  assert_eq!(supervision.request_abort(), None);
}

/// A worker death without an abort takes the run with it (the normal
/// recovery flow owns the surface); an abort-requested run is
/// declared terminal on the spot, once — the late watch task finds
/// nothing left to declare.
#[test]
fn worker_gone_declares_only_aborted_runs() {
  let plain = supervision_with_run(CompactionReason::Manual);
  assert_eq!(plain.observe_worker_gone(), None);
  assert_eq!(plain.request_abort(), None, "the slot cleared");

  let aborted = supervision_with_run(CompactionReason::Manual);
  let epoch = aborted.request_abort().expect("armed run");
  assert_eq!(
    aborted
      .observe_worker_gone()
      .map(|declared| declared.active_session_id),
    Some("session-a".to_string())
  );
  assert_eq!(
    aborted.declare_terminal_if_unresolved(epoch),
    None,
    "the watch never redeclares a worker-gone declaration"
  );
}

/// The fallback arm (an abort with no observed run and no answering
/// worker): armed, already abort-requested, reason `manual`.
#[test]
fn fallback_arm_is_abort_requested_manual() {
  let supervision = CompactionSupervision::default();
  let epoch = supervision
    .arm_aborted_fallback("session-a")
    .expect("empty slot arms");
  assert_eq!(
    supervision.declare_terminal_if_unresolved(epoch),
    Some(TerminalCompaction {
      active_session_id: "session-a".to_string(),
      reason: CompactionReason::Manual,
    })
  );
}

/// The fallback never stomps a run that armed during the probe wait:
/// the abort lands on the live run (its epoch, its reason), and a
/// terminal leftover yields no fallback at all.
#[test]
fn fallback_arm_respects_a_live_run() {
  let supervision = supervision_with_run(CompactionReason::Threshold);
  let epoch = supervision
    .arm_aborted_fallback("session-a")
    .expect("live run takes the abort");
  assert_eq!(
    supervision
      .declare_terminal_if_unresolved(epoch)
      .map(|declared| declared.reason),
    Some(CompactionReason::Threshold)
  );
  assert_eq!(
    supervision.arm_aborted_fallback("session-a"),
    None,
    "a terminal leftover arms nothing"
  );
}

/// A delayed `compaction_start` replaces the fallback's synthetic run
/// and carries the abort onto the real run it reveals (the fallback
/// armed before the stalled frame landed): the carried epoch is what
/// the reader's watcher declares against, the fallback's old watcher
/// never matches again, and the declaration carries the real run's
/// reason.
#[test]
fn a_delayed_start_frame_carries_the_fallback_abort() {
  let supervision = CompactionSupervision::default();
  let fallback_epoch = supervision
    .arm_aborted_fallback("session-a")
    .expect("empty slot arms");
  let carried = supervision
    .arm("session-a", CompactionReason::Threshold)
    .expect("the pending fallback abort carries");
  assert_ne!(fallback_epoch, carried);
  assert_eq!(
    supervision.declare_terminal_if_unresolved(fallback_epoch),
    None,
    "the old watcher never matches again"
  );
  assert_eq!(
    supervision.declare_terminal_if_unresolved(carried),
    Some(TerminalCompaction {
      active_session_id: "session-a".to_string(),
      reason: CompactionReason::Threshold,
    })
  );
}

/// A normal replacement never carries an abort: a fresh run is a
/// fresh subject — the replaced run's watcher exits and a new abort
/// takes the new epoch.
#[test]
fn a_normal_replacement_arms_unaborted() {
  let supervision = supervision_with_run(CompactionReason::Manual);
  let aborted = supervision.request_abort().expect("armed run");
  assert_eq!(
    supervision.arm("session-a", CompactionReason::Threshold),
    None
  );
  assert_eq!(
    supervision.declare_terminal_if_unresolved(aborted),
    None,
    "the old watcher never matches the fresh run"
  );
  let fresh = supervision.request_abort().expect("re-armed run");
  assert_ne!(aborted, fresh);
  assert_eq!(
    supervision
      .declare_terminal_if_unresolved(fresh)
      .map(|declared| declared.reason),
    Some(CompactionReason::Threshold)
  );
}

/// Epochs never recycle across slot clears: a watch from a settled
/// run cannot match a later run that reused the slot.
#[test]
fn epochs_stay_monotonic_across_clears() {
  let supervision = supervision_with_run(CompactionReason::Manual);
  let first = supervision.request_abort().expect("armed run");
  supervision.observe_end();
  supervision.arm("session-a", CompactionReason::Manual);
  let second = supervision.request_abort().expect("re-armed run");
  assert_ne!(first, second);
  assert_eq!(supervision.declare_terminal_if_unresolved(first), None);
}

/// The journal round-trip: declare persists, pending reads it back
/// after a reopen (a supervisor restart), consumption removes it, and
/// a settled end clears it.
#[test]
fn journal_survives_restart_until_consumed_or_cleared() {
  let dir = std::env::temp_dir().join(format!("pa-comp-sup-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let path = dir.join("compaction-supervision.jsonl");
  {
    let mut journal = TerminalCompactionJournal::open(&path).unwrap();
    journal
      .declare(TerminalCompactionRecord {
        version: 1,
        r#type: TERMINAL_COMPACTION_RECORD_TYPE.to_string(),
        active_session_id: "session-a".to_string(),
        session_file: Some("/sessions/a.jsonl".to_string()),
        reason: CompactionReason::Threshold,
        declared_at: "2026-09-23T00:00:00Z".to_string(),
      })
      .unwrap();
    let pending = journal
      .pending("session-a")
      .unwrap()
      .expect("declared record");
    assert_eq!(pending.reason, CompactionReason::Threshold);
  }
  // A supervisor restart: the record is still pending.
  {
    let mut journal = TerminalCompactionJournal::open(&path).unwrap();
    assert!(journal.pending("session-a").unwrap().is_some());
    journal.consume("session-a").unwrap();
    assert_eq!(journal.pending("session-a").unwrap(), None, "consumed");
  }
  {
    let mut journal = TerminalCompactionJournal::open(&path).unwrap();
    assert_eq!(journal.pending("session-a").unwrap(), None);
  }
  // A settled end clears even a pending record.
  {
    let mut journal = TerminalCompactionJournal::open(&path).unwrap();
    journal
      .declare(TerminalCompactionRecord {
        version: 1,
        r#type: TERMINAL_COMPACTION_RECORD_TYPE.to_string(),
        active_session_id: "session-b".to_string(),
        session_file: None,
        reason: CompactionReason::Manual,
        declared_at: "2026-09-23T00:00:01Z".to_string(),
      })
      .unwrap();
    journal.clear("session-b").unwrap();
    let mut reopened = TerminalCompactionJournal::open(&path).unwrap();
    assert_eq!(reopened.pending("session-b").unwrap(), None);
  }
}

/// A manual declaration never displaces a pending record: the
/// empty-slot fallback after a supervisor restart must not trade
/// the wedged auto run's still-unconsumed disclosure (its record is
/// the only one the replay persists a row for) for an inert manual
/// one — not on the durable row, not on the retryable slot — while a
/// fresh auto declaration supersedes a retryable predecessor.
#[test]
fn a_manual_declaration_never_displaces_a_pending_record() {
  let dir = std::env::temp_dir().join(format!("pa-comp-sup-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let path = dir.join("compaction-supervision.jsonl");
  let record = |reason: CompactionReason| TerminalCompactionRecord {
    version: 1,
    r#type: TERMINAL_COMPACTION_RECORD_TYPE.to_string(),
    active_session_id: "session-a".to_string(),
    session_file: Some("/sessions/a.jsonl".to_string()),
    reason,
    declared_at: "2026-09-23T00:00:00Z".to_string(),
  };

  // Durable displacement: the manual fallback declaration after a
  // supervisor restart leaves the auto record pending.
  let mut journal = TerminalCompactionJournal::open(&path).unwrap();
  journal
    .declare(record(CompactionReason::Threshold))
    .unwrap();
  journal.declare(record(CompactionReason::Manual)).unwrap();
  assert_eq!(
    journal.pending("session-a").unwrap().expect("kept").reason,
    CompactionReason::Threshold
  );
  // The manual record is not on disk either.
  let on_disk = std::fs::read_to_string(&path).unwrap();
  assert!(on_disk.contains("\"threshold\""));
  assert!(!on_disk.contains("\"manual\""));

  let path2 = dir.join("compaction-supervision-2.jsonl");
  let mut failing = TerminalCompactionJournal::open(&path2).unwrap();
  std::fs::create_dir_all(&path2).unwrap();
  assert!(failing
    .declare(record(CompactionReason::Threshold))
    .is_err());
  failing.declare(record(CompactionReason::Manual)).unwrap();
  assert!(
    failing.pending("session-a").is_err(),
    "the threshold retry still fails"
  );
  std::fs::remove_dir(&path2).unwrap();
  let pending = failing.pending("session-a").unwrap().expect("retried");
  assert_eq!(
    pending.reason,
    CompactionReason::Threshold,
    "the manual record never landed"
  );
  failing.declare(record(CompactionReason::Overflow)).unwrap();
  assert_eq!(
    failing
      .pending("session-a")
      .unwrap()
      .expect("overflow record")
      .reason,
    CompactionReason::Overflow,
    "a fresh auto declaration supersedes the retryable predecessor"
  );
  let _ = std::fs::remove_dir_all(&dir);
}

/// A declaration whose durable write failed is not lost: it stays
/// retryable and the replacement replay's `pending` retries it; once
/// the storage accepts the write the record is durable exactly like
/// a first-try declaration, and a settled end drops the retryable
/// declaration like a pending record.
#[test]
fn a_failed_durable_write_stays_retryable_until_the_replay() {
  let dir = std::env::temp_dir().join(format!("pa-comp-sup-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let path = dir.join("compaction-supervision.jsonl");
  let record = || TerminalCompactionRecord {
    version: 1,
    r#type: TERMINAL_COMPACTION_RECORD_TYPE.to_string(),
    active_session_id: "session-a".to_string(),
    session_file: Some("/sessions/a.jsonl".to_string()),
    reason: CompactionReason::Threshold,
    declared_at: "2026-09-23T00:00:00Z".to_string(),
  };
  let mut failing = TerminalCompactionJournal::open(&path).unwrap();
  std::fs::create_dir_all(&path).unwrap();
  assert!(failing.declare(record()).is_err());
  assert!(
    failing.pending("session-a").is_err(),
    "the retry failed too"
  );
  // The storage heals: the replay's retry lands the record and the
  // durable journal holds it for the create payload.
  std::fs::remove_dir(&path).unwrap();
  let pending = failing.pending("session-a").unwrap().expect("retried");
  assert_eq!(pending.reason, CompactionReason::Threshold);
  let reloaded = TerminalCompactionJournal::open(&path).unwrap();
  assert!(reloaded.latest.contains_key("session-a"));

  // A settled end drops a retryable declaration like a pending one.
  let path2 = dir.join("compaction-supervision-2.jsonl");
  let mut journal = TerminalCompactionJournal::open(&path2).unwrap();
  std::fs::create_dir_all(&path2).unwrap();
  assert!(journal.declare(record()).is_err());
  journal.clear("session-a").unwrap();
  std::fs::remove_dir(&path2).unwrap();
  assert!(
    journal.pending("session-a").unwrap().is_none(),
    "the cleared record never reappears"
  );
  let _ = std::fs::remove_dir_all(&dir);
}
