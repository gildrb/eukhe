use super::*;
use crate::session_store::{session_file_name, SessionFile};
use eukhe_core::orchestration::cron::AgentCronJob;
use std::io::Write;

fn temp_dir() -> PathBuf {
  let dir = std::env::temp_dir().join(format!("pa-stop-cleanup-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  dir
}

fn write_session(dir: &Path, name: Option<&str>) -> (String, PathBuf) {
  let mut session = SessionFile::create("/work", None, 0);
  if let Some(name) = name {
    session.append_session_info(name);
  }
  session.append_message(&serde_json::json!({
      "role": "user", "content": "hi", "timestamp": 1u64
  }));
  let path = dir.join(session_file_name(session.session_id()));
  session.set_path(path.clone());
  // The live state a fresh session carries (the worker's create
  // appends it): the wake-scan gate requires it.
  let _ = session.append_session_state("active");
  session.rewrite().unwrap();
  (session.session_id().to_string(), path)
}

fn write_job(session_file: &Path, session_id: &str, job_id: &str) {
  let dir = session_artifact_dir(session_file, session_id).unwrap();
  std::fs::create_dir_all(&dir).unwrap();
  let jobs = serde_json::json!([{
      "id": job_id,
      "status": "active",
      "source": "rlm_heartbeat",
      "runtimeKind": "subagent",
      "activeSessionId": session_id,
      "sessionId": session_id,
      "sessionFile": session_file.to_string_lossy(),
      "cwd": "/work",
      "prompt": "liveness ping",
      "label": "lane-liveness",
      "schedule": { "kind": "interval", "expression": "every 2m", "intervalMs": 120_000 },
      "createdAt": "2026-01-01T00:00:00Z",
      "updatedAt": "2026-01-01T00:00:00Z",
      "runCount": 0,
      "nextRunAt": "2026-01-01T00:02:00Z",
  }]);
  std::fs::write(
    dir.join("scheduled-jobs.json"),
    serde_json::json!({ "jobs": jobs, "dispatches": [] }).to_string(),
  )
  .unwrap();
}

fn read_job(session_file: &Path, session_id: &str) -> AgentCronJob {
  let dir = session_artifact_dir(session_file, session_id).unwrap();
  let raw: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(dir.join("scheduled-jobs.json")).unwrap())
      .unwrap();
  serde_json::from_value(raw["jobs"][0].clone()).unwrap()
}

/// A killed tree under `base`: the root and its ledger child both hold
/// active heartbeat jobs; the finalize cancels every member's jobs and
/// marks the root file archived.
fn assert_finalize_cancels_the_tree_and_archives_the_root(base: &Path) {
  let agent_dir = base.join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).unwrap();

  let (root_id, root_file) = write_session(&sessions_dir, Some("orchestrator"));
  let (child_id, child_file) = write_session(&sessions_dir, Some("lane"));
  // The ledger edge parent -> child.
  let ledger = RlmSpawnLedger::new(&agent_dir, &sessions_dir, |_| {});
  ledger
    .append_spawn(&crate::rlm_ledger::RlmSpawnInput {
      child_id: "child-1".to_string(),
      parent: root_file.to_string_lossy().to_string(),
      child: child_file.to_string_lossy().to_string(),
      depth: 1,
      name: "lane".to_string(),
    })
    .unwrap();

  write_job(&root_file, &root_id, "job-root");
  write_job(&child_file, &child_id, "job-child");

  let live: HashSet<String> = HashSet::new();
  let (cancelled, archive_error) =
    finalize_archived_stop(&agent_dir, &sessions_dir, &root_file, &live);
  assert!(archive_error.is_none());
  assert_eq!(cancelled, 2, "the root and child jobs both cancel");
  assert_eq!(
    read_job(&root_file, &root_id).status,
    eukhe_core::orchestration::cron::JobStatus::Cancelled
  );
  assert_eq!(
    read_job(&child_file, &child_id).status,
    eukhe_core::orchestration::cron::JobStatus::Cancelled
  );
  // The archived-state belt landed on the root's (imported) storage.
  let info = read_session_info(&root_file).unwrap();
  assert_eq!(info.state.as_deref(), Some("archived"));
}

#[test]
fn finalize_cancels_the_tree_and_archives_the_root() {
  assert_finalize_cancels_the_tree_and_archives_the_root(&temp_dir());
}

/// A tree reached through a symlinked directory (macOS's temp dir sits
/// behind `/var` -> `/private/var`): the walk holds canonical paths while
/// the jobs recorded the linked spelling, and both still cancel.
#[test]
fn finalize_cancels_a_tree_whose_jobs_recorded_a_symlinked_path() {
  let root = tempfile::tempdir().unwrap();
  let real = root.path().join("real");
  std::fs::create_dir_all(&real).unwrap();
  let linked = root.path().join("linked");
  std::os::unix::fs::symlink(&real, &linked).unwrap();
  assert_finalize_cancels_the_tree_and_archives_the_root(&linked);
}

/// A legacy file not imported yet is imported under the session lease
/// and archived in its durable storage; the legacy file is never
/// written.
#[test]
fn archiving_a_legacy_session_imports_it_and_leaves_the_file_unchanged() {
  let root = temp_dir();
  let agent_dir = root.join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).unwrap();
  let (session_id, legacy) = write_session(&sessions_dir, Some("lane"));
  let before = std::fs::read(&legacy).unwrap();

  ensure_archived_state(&agent_dir, &legacy).unwrap();

  let storage = sessions_dir.join(&session_id);
  assert!(storage.join("main.jsonl").is_file());
  assert_eq!(
    read_session_info(&storage).map(|info| (info.id, info.state)),
    Some((session_id, Some("archived".to_owned())))
  );
  assert_eq!(std::fs::read(&legacy).unwrap(), before);
}

/// A live worker covering any tree member owns its stores again: the
/// stale stop must not kill its schedules.
#[test]
fn finalize_skips_a_tree_a_live_worker_covers() {
  let root = temp_dir();
  let agent_dir = root.join("agent");
  std::fs::create_dir_all(&agent_dir).unwrap();
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).unwrap();

  let (root_id, root_file) = write_session(&sessions_dir, None);
  write_job(&root_file, &root_id, "job-root");

  let live: HashSet<String> = [canonical_session_path(&root_file)
    .to_string_lossy()
    .to_string()]
  .into_iter()
  .collect();
  let (cancelled, _) = finalize_archived_stop(&agent_dir, &sessions_dir, &root_file, &live);
  assert_eq!(cancelled, 0, "a covered tree keeps its schedules");
  assert_eq!(
    read_job(&root_file, &root_id).status,
    eukhe_core::orchestration::cron::JobStatus::Active
  );
}

/// A tombstoned child with a frozen transcript: the capture appends the
/// usage amendment and the transcript survives (the sweep is the
/// caller's, and it never runs before the capture).
#[test]
fn capture_reads_the_frozen_transcript_before_any_sweep() {
  let root = temp_dir();
  let agent_dir = root.join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).unwrap();
  let (_, parent_file) = write_session(&sessions_dir, Some("orchestrator"));
  let (_, child_file) = write_session(&sessions_dir, Some("lane"));
  let ledger = RlmSpawnLedger::new(&agent_dir, &sessions_dir, |_| {});
  ledger
    .append_spawn(&crate::rlm_ledger::RlmSpawnInput {
      child_id: "sub-1".to_string(),
      parent: parent_file.to_string_lossy().to_string(),
      child: child_file.to_string_lossy().to_string(),
      depth: 1,
      name: "lane".to_string(),
    })
    .unwrap();
  // The tombstone lands before the kill (the revival window); the
  // capture only runs after the kill reply settles the file.
  ledger
    .append_delete(
      "sub-1",
      &child_file.to_string_lossy(),
      crate::rlm_ledger::RlmLedgerDeleteReason::User,
    )
    .unwrap();
  // A killed-mid-turn child: an aborted assistant row with partial
  // usage is already durable (the kill reply was the barrier).
  let usage_row = serde_json::json!({
      "type": "message", "id": "m-aborted",
      "message": {
          "role": "assistant",
          "stopReason": "aborted",
          "usage": {
              "input": 4_000, "output": 400, "cacheRead": 0, "cacheWrite": 0,
              "totalTokens": 4_400,
              "cost": { "input": 0.05, "output": 0.01, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.06 }
          }
      }
  });
  {
    let mut file = std::fs::OpenOptions::new()
      .append(true)
      .open(&child_file)
      .unwrap();
    writeln!(file, "{usage_row}").unwrap();
  }
  let captured =
    append_deleted_child_usage_amendments(&ledger, &child_file.to_string_lossy(), "sub-1");
  assert_eq!(captured, Some(1), "the one tombstoned edge is amended");
  let edges = ledger.edges(true).unwrap();
  assert_eq!(edges.len(), 1);
  let snapshot = edges[0]
    .deleted_usage
    .clone()
    .expect("the snapshot rides the edge");
  assert!((snapshot.cost - 0.06).abs() < 1e-9);
  let live_bucket = ledger.deleted_descendant_usage_by_parent().unwrap();
  let parent_key = canonical_session_path(&parent_file)
    .to_string_lossy()
    .to_string();
  assert!(
    !live_bucket.contains_key(&parent_key),
    "a live transcript's spend rides its own row, not the bucket"
  );
  // The sweep never ran: the transcript is the lazy fallback's copy.
  assert!(child_file.is_file());
  // The transcript dies (the sweep or a later delete): the bucket's
  // snapshot is now the only carrier — the spend survives.
  std::fs::remove_file(&child_file).unwrap();
  let bucket = ledger.deleted_descendant_usage_by_parent().unwrap();
  assert!((bucket[&parent_key].cost - 0.06).abs() < 1e-9);
}

/// Invariant A: the snapshot is OWN usage, never the attribution
/// aggregate. A child whose file folds a deleted grandchild's spend
/// (own 0.40 + attributed 0.10 = total 0.50) must capture 0.40: the
/// bucket's post-order fold re-adds the grandchild's own snapshot, and
/// an aggregate snapshot would double count it.
#[test]
fn capture_is_own_only_never_the_attribution_aggregate() {
  let root = temp_dir();
  let agent_dir = root.join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).unwrap();
  let (_, parent_file) = write_session(&sessions_dir, None);
  let (_, child_file) = write_session(&sessions_dir, None);
  let ledger = RlmSpawnLedger::new(&agent_dir, &sessions_dir, |_| {});
  ledger
    .append_spawn(&crate::rlm_ledger::RlmSpawnInput {
      child_id: "sub-1".to_string(),
      parent: parent_file.to_string_lossy().to_string(),
      child: child_file.to_string_lossy().to_string(),
      depth: 1,
      name: "lane".to_string(),
    })
    .unwrap();
  ledger
    .append_delete(
      "sub-1",
      &child_file.to_string_lossy(),
      crate::rlm_ledger::RlmLedgerDeleteReason::User,
    )
    .unwrap();
  let usage_block = |total: f64| {
    serde_json::json!({
        "input": 1_000, "output": 100, "cacheRead": 0, "cacheWrite": 0,
        "totalTokens": 1_100,
        "cost": { "input": total, "output": 0.0, "cacheRead": 0.0, "cacheWrite": 0.0, "total": total }
    })
  };
  // The child's own row (0.40) + the grandchild's attribution folded
  // onto it (childUsage 0.10, aggregate 0.50).
  let rows = [
    serde_json::json!({
        "type": "message", "id": "m1",
        "message": { "role": "assistant", "usage": usage_block(0.40) }
    }),
    serde_json::json!({
        "type": "child_usage_attributed", "targetId": "m1",
        "childUsage": usage_block(0.10), "aggregateUsage": usage_block(0.50)
    }),
  ];
  {
    let mut file = std::fs::OpenOptions::new()
      .append(true)
      .open(&child_file)
      .unwrap();
    for row in rows {
      writeln!(file, "{row}").unwrap();
    }
  }
  let totals = crate::session_usage::read_session_usage(&child_file).unwrap();
  assert!(
    (totals.total.cost.total.as_f64() - 0.50).abs() < 1e-9,
    "the file's fold"
  );
  assert!(
    (totals.own.cost.total.as_f64() - 0.40).abs() < 1e-9,
    "the own read"
  );
  append_deleted_child_usage_amendments(&ledger, &child_file.to_string_lossy(), "sub-1").unwrap();
  let snapshot = ledger.edges(true).unwrap()[0]
    .deleted_usage
    .clone()
    .expect("captured");
  assert!(
    (snapshot.cost - 0.40).abs() < 1e-9,
    "own-only snapshot (0.40), never the aggregate (0.50): got {}",
    snapshot.cost
  );
}

/// A live child, a plain kill, an unknown path: no tombstone, no
/// capture — the deletion stays retryable and nothing is swept.
#[test]
fn capture_skips_live_children_and_plain_kills() {
  let root = temp_dir();
  let agent_dir = root.join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).unwrap();
  let (_, parent_file) = write_session(&sessions_dir, None);
  let (_, child_file) = write_session(&sessions_dir, None);
  let ledger = RlmSpawnLedger::new(&agent_dir, &sessions_dir, |_| {});
  ledger
    .append_spawn(&crate::rlm_ledger::RlmSpawnInput {
      child_id: "sub-1".to_string(),
      parent: parent_file.to_string_lossy().to_string(),
      child: child_file.to_string_lossy().to_string(),
      depth: 1,
      name: "lane".to_string(),
    })
    .unwrap();
  // Still live: no capture (kill-failure retryability — the child
  // keeps its transcript, its row, and its retryability).
  assert_eq!(
    append_deleted_child_usage_amendments(&ledger, &child_file.to_string_lossy(), "sub-1"),
    None
  );
  // A path the ledger never knew: nothing to capture.
  assert_eq!(
    append_deleted_child_usage_amendments(&ledger, "/nowhere/x.jsonl", ""),
    None
  );
}

/// The adoption finalize's consult passes no child id: every tombstoned
/// edge at the path receives the amendment (a raced path has more than
/// one; both carry the same transcript's snapshot).
#[test]
fn capture_with_no_child_id_amends_every_tombstoned_edge() {
  let root = temp_dir();
  let agent_dir = root.join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).unwrap();
  let (_, parent_file) = write_session(&sessions_dir, None);
  let (_, child_file) = write_session(&sessions_dir, None);
  let ledger = RlmSpawnLedger::new(&agent_dir, &sessions_dir, |_| {});
  for child_id in ["sub-1", "sub-2"] {
    ledger
      .append_spawn(&crate::rlm_ledger::RlmSpawnInput {
        child_id: child_id.to_string(),
        parent: parent_file.to_string_lossy().to_string(),
        child: child_file.to_string_lossy().to_string(),
        depth: 1,
        name: "lane".to_string(),
      })
      .unwrap();
    ledger
      .append_delete(
        child_id,
        &child_file.to_string_lossy(),
        crate::rlm_ledger::RlmLedgerDeleteReason::User,
      )
      .unwrap();
  }
  let captured = append_deleted_child_usage_amendments(&ledger, &child_file.to_string_lossy(), "");
  assert_eq!(captured, Some(0), "no billable usage: no amendment");
  for edge in ledger.edges(true).unwrap() {
    assert_eq!(edge.deleted_usage, None);
  }
}
