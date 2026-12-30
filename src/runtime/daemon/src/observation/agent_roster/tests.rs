use super::*;
use eukhe_types::daemon::agent_roster::AgentRosterStatus;
use serde_json::json;
use std::sync::Mutex;

/// The store is not Sync-friendly in tests through `&mut`; the
/// supervisor holds it behind a lock, so tests do too.
fn locked() -> Mutex<AgentRoster> {
  Mutex::new(AgentRoster::new())
}

fn summary(agent: &str, active: Option<&str>, file: Option<&str>) -> Value {
  json!({
      "sessionId": agent,
      "activeSessionId": active,
      "sessionFile": file,
      "activity": "idle",
  })
}

#[test]
fn write_classifies_and_indexes() {
  let roster = locked();
  let mut roster = roster.lock().unwrap();
  let entry = roster.write_summary(
    summary("s1", Some("a1"), Some("/tmp/s1.jsonl")),
    Some("w1"),
    None,
  );
  assert_eq!(entry.status, AgentRosterStatus::Idle);
  assert_eq!(entry.agent_id, "s1");
  // A working activity reclassifies to running.
  let mut working = summary("s1", Some("a1"), Some("/tmp/s1.jsonl"));
  working["activity"] = json!("working");
  let entry = roster.write_summary(working, Some("w1"), None);
  assert_eq!(entry.status, AgentRosterStatus::Running);
}

#[test]
fn session_file_ownership_converges() {
  let roster = locked();
  let mut roster = roster.lock().unwrap();
  roster.write_summary(
    summary("s1", Some("a1"), Some("/tmp/shared.jsonl")),
    Some("w1"),
    None,
  );
  // A new agent claiming the same session file evicts the old owner.
  roster.write_summary(
    summary("s2", Some("a2"), Some("/tmp/shared.jsonl")),
    Some("w2"),
    None,
  );
  assert!(roster.get("s1").is_none());
  assert!(roster.get("s2").is_some());
  assert_eq!(roster.entries().len(), 1);
}

#[test]
fn delete_is_idempotent() {
  let roster = locked();
  let mut roster = roster.lock().unwrap();
  roster.write_summary(summary("s1", Some("a1"), None), Some("w1"), None);
  roster.delete("s1");
  assert!(roster.get("s1").is_none());
  // Deleting an absent id is a no-op.
  roster.delete("s1");
}

#[test]
fn queued_children_classify_running_with_label() {
  let roster = locked();
  let mut roster = roster.lock().unwrap();
  let mut queued = summary("child1", None, None);
  queued["queuedChild"] = json!(true);
  let entry = roster.write_summary(queued, Some("w1"), None);
  assert_eq!(entry.status, AgentRosterStatus::Running);
  assert_eq!(entry.status_label.as_deref(), Some("queued"));
}

#[test]
fn seeded_rows_carry_the_marker_and_never_double_key() {
  let roster = locked();
  let mut roster = roster.lock().unwrap();
  let seeded = roster.write_seeded(
    json!({
        "sessionId": "sub-1",
        "runtimeKind": "subagent",
        "rlmChildId": "sub-1",
        "parentSessionPath": "/tmp/parent.jsonl",
        "sessionFile": "/tmp/artifacts/sub-1.jsonl",
        "activity": "idle",
    }),
    true,
  );
  assert_eq!(seeded.status, AgentRosterStatus::Inactive);
  assert_eq!(seeded.seeded_cwd, Some(true));
  assert_eq!(seeded.worker_id, None);
  assert_eq!(seeded.agent_id, "/tmp/parent.jsonl#sub-1");
  // The session-file index answers the seed's duplicate guard
  // (a nonexistent file keys by its raw path).
  assert_eq!(
    roster.by_session_file("/tmp/artifacts/sub-1.jsonl"),
    Some(&seeded)
  );
  assert!(roster.by_session_file("/tmp/other.jsonl").is_none());
  // A hydrated seed loses the marker on rewrite.
  let hydrated = roster.write_seeded(
    json!({
        "sessionId": "sub-1",
        "runtimeKind": "subagent",
        "rlmChildId": "sub-1",
        "parentSessionPath": "/tmp/parent.jsonl",
        "sessionFile": "/tmp/artifacts/sub-1.jsonl",
        "cwd": "/tmp/project",
        "activity": "idle",
    }),
    false,
  );
  assert_eq!(hydrated.seeded_cwd, None);
  assert_eq!(hydrated.summary["cwd"], "/tmp/project");
}

#[test]
fn worker_entries_filter_by_worker() {
  let roster = locked();
  let mut roster = roster.lock().unwrap();
  roster.write_summary(summary("s1", Some("a1"), None), Some("w1"), None);
  roster.write_summary(summary("s2", Some("a2"), None), Some("w2"), None);
  let w1 = roster.entries_for_worker("w1");
  assert_eq!(w1.len(), 1);
  assert_eq!(w1[0].agent_id, "s1");
}

#[test]
fn delta_sequence_gate_drops_stale_snapshots() {
  let roster = locked();
  let mut roster = roster.lock().unwrap();
  // In order: applied.
  assert!(roster.accept_delta_sequence("w1", "i1", 1));
  assert!(roster.accept_delta_sequence("w1", "i1", 2));
  // A delayed older snapshot (delivered after a newer one) is stale:
  // equal or lower sequences never overwrite the newer state.
  assert!(!roster.accept_delta_sequence("w1", "i1", 1));
  assert!(!roster.accept_delta_sequence("w1", "i1", 2));
  // Unsequenced (0 / absent) always applies.
  assert!(roster.accept_delta_sequence("w1", "i1", 0));
  // Another worker's slot is independent.
  assert!(roster.accept_delta_sequence("w2", "i1", 1));

  roster.note_worker_generation("w1", "i2");
  assert!(!roster.accept_delta_sequence("w1", "i1", 9_000_000));
  assert!(roster.accept_delta_sequence("w1", "i2", 1));
  assert!(roster.accept_delta_sequence("w1", "i2", 2));
  assert!(!roster.accept_delta_sequence("w1", "i2", 1));
  // A same-generation re-register keeps the slot untouched (the
  // counter never restarted, so the applied watermark still gates).
  roster.note_worker_generation("w1", "i2");
  assert!(!roster.accept_delta_sequence("w1", "i2", 1));
  // The stop cleanup forgets the worker's slot: the next frame
  // starts a fresh slot (its generation becomes the named one).
  roster.forget_worker_sequences("w1");
  assert!(roster.accept_delta_sequence("w1", "i1", 1));
  assert!(!roster.accept_delta_sequence("w1", "i2", 1));
}

#[test]
fn pull_gate_orders_authoritative_writes_by_the_snapshot_counter() {
  let roster = locked();
  let mut roster = roster.lock().unwrap();
  assert!(roster.accept_roster_pull("w1", "i1", Some(0)));
  assert!(roster.accept_delta_sequence("w1", "i1", 1));
  assert!(roster.accept_roster_pull("w1", "i1", None));
  assert!(roster.accept_roster_pull("w1", "i1", Some(5)));
  assert!(!roster.accept_delta_sequence("w1", "i1", 5));
  assert!(!roster.accept_delta_sequence("w1", "i1", 4));
  assert!(roster.accept_delta_sequence("w1", "i1", 6));
  // The raise never lowers the watermark.
  assert!(!roster.accept_roster_pull("w1", "i1", Some(3)));
  assert!(roster.accept_roster_pull("w1", "i1", Some(6)));
  // A pull whose counter is below the applied watermark is stale:
  // a delta stamped after the pull's snapshot already applied.
  assert!(roster.accept_delta_sequence("w1", "i1", 8));
  assert!(!roster.accept_roster_pull("w1", "i1", Some(7)));
  assert!(!roster.accept_roster_pull("w1", "i1", Some(0)));
  roster.note_worker_generation("w1", "i2");
  assert!(!roster.accept_roster_pull("w1", "i1", Some(9_000_000)));
  assert!(!roster.accept_roster_pull("w1", "i1", Some(0)));
  assert!(roster.accept_roster_pull("w1", "i2", Some(0)));
  assert!(roster.accept_roster_pull("w1", "i2", Some(3)));
  assert!(!roster.accept_delta_sequence("w1", "i2", 3));
  assert!(roster.accept_delta_sequence("w1", "i2", 4));
}

#[test]
fn replacement_watermarks_stay_bounded() {
  let roster = locked();
  let mut roster = roster.lock().unwrap();
  // Repeated replacements never grow the store: one slot per
  // worker, flipped by the registration note, dropped on stop.
  for generation in 1..=64 {
    roster.note_worker_generation("w1", &format!("i{generation}"));
    assert!(roster.accept_delta_sequence("w1", &format!("i{generation}"), 1));
    assert!(roster.accept_roster_pull("w1", &format!("i{generation}"), Some(2)));
    assert_eq!(roster.delta_watermarks.len(), 1);
    // Every earlier generation's delayed frames and pulls drop.
    assert!(!roster.accept_delta_sequence("w1", &format!("i{}", generation - 1), 5));
    assert!(!roster.accept_roster_pull("w1", &format!("i{}", generation - 1), Some(5)));
  }
  roster.forget_worker_sequences("w1");
  assert!(roster.delta_watermarks.is_empty());
}

/// The bucket folds' ordering rule (the delta watermark's twin): a
/// fold that started earlier never overwrites a bucket applied by a
/// newer one, whatever order the two folds FINISH in.
#[test]
fn an_older_bucket_fold_never_overwrites_a_newer_one() {
  let roster = locked();
  let mut roster = roster.lock().unwrap();
  let parent = roster.write_summary(
    summary("s1", Some("a1"), Some("/tmp/s1.jsonl")),
    Some("w1"),
    None,
  );
  let file = canonical_roster_path("/tmp/s1.jsonl");
  let older = HashMap::from([(
    file.clone(),
    SessionUsageSummary {
      input_tokens: 1_000,
      output_tokens: 100,
      cost: 0.30,
    },
  )]);
  let newer = HashMap::from([(
    file,
    SessionUsageSummary {
      input_tokens: 2_000,
      output_tokens: 200,
      cost: 0.55,
    },
  )]);
  // Two folds read the ledger; the newer one applies first (the
  // older fold's blocking read finished last).
  let older_ticket = roster.begin_bucket_fold();
  let newer_ticket = roster.begin_bucket_fold();
  let applied = roster.set_deleted_descendant_usage(newer_ticket, newer);
  assert_eq!(applied.len(), 1, "the newer fold rewrites the parent's row");
  assert_eq!(
    roster.set_deleted_descendant_usage(older_ticket, older),
    Vec::<AgentRosterEntry>::new(),
    "the older fold never overwrites the newer applied bucket"
  );
  assert_eq!(
    roster.get(&parent.agent_id),
    applied.first(),
    "the newer bucket stays on the row"
  );
}
