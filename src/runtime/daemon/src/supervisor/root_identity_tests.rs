use std::sync::Arc;

use eukhe_types::daemon::DaemonWorkerDescriptor;
use serde_json::json;

use crate::observation::supervisor_roster::WorkerRosterDelta;
use crate::supervisor::registry::ResidentWorker;
use crate::supervisor::Supervisor;

/// A supervisor with one registered resident whose address matches its
/// roster row (`w-a`), carrying a persisted root identity the deltas can
/// move.
async fn supervisor_with_movable_worker(dir: &std::path::Path) -> Arc<Supervisor> {
  let supervisor = Arc::new(
    Supervisor::new(crate::supervisor::SupervisorOptions {
      socket_path: dir.join("daemon.sock"),
      agent_dir: dir.join("agent"),
    })
    .expect("supervisor"),
  );
  let descriptor: DaemonWorkerDescriptor = serde_json::from_value(json!({
      "version": 2,
      "workerId": "w-a",
      "pid": 0,
      "socketPath": "/tmp/none.sock",
      "recoveryJournalPath": "/tmp/none.jsonl",
      "supervisorSocketPath": "/tmp/none.sock",
      "authenticationToken": "token-a",
      "rootActiveSessionId": "w-a",
      "rootSessionId": "s0",
      "sessionFile": dir.join("s0.jsonl").to_string_lossy(),
      "createdAt": "2026-09-30T00:00:00Z",
      "updatedAt": "2026-09-30T00:00:00Z",
      "lifecycle": "ready",
      "createCommand": { "sessionPath": dir.join("s0.jsonl").to_string_lossy() },
      "consecutiveFailures": 0,
  }))
  .expect("descriptor");
  let resident = ResidentWorker::new("w-a".to_string(), descriptor, dir.join("w-a.json"));
  supervisor.registry.insert(resident).await;
  supervisor
}

/// One root-slot swap summary: the worker `w-a` now serves `session`
/// out of `file`.
fn swap_summary(dir: &std::path::Path, session: &str, file: &str) -> serde_json::Value {
  json!({
      "id": "w-a",
      "lifecycle": "live",
      "activity": "idle",
      "isSessionActive": false,
      "activeSessionId": "w-a",
      "sessionId": session,
      "sessionFile": dir.join(file).to_string_lossy(),
      "sessionName": "movable",
      "cwd": dir.to_string_lossy(),
      "rlmDepth": 0,
      "runtimeKind": "top-level",
      "messageCount": 1,
      "attachedClients": 0,
      "thinkingLevel": "default",
      "workerState": "ready",
  })
}

/// Drive one accepted roster delta for the worker (a sequenced
/// generation, the real handler path).
async fn drive_delta(supervisor: &Arc<Supervisor>, summary: serde_json::Value, sequence: u64) {
  let response = supervisor
    .handle_worker_roster_delta(
      "d",
      "worker_roster_delta",
      WorkerRosterDelta {
        worker_token: "token-a".to_string(),
        summary,
        removed: Vec::new(),
        sequence: Some(sequence),
        worker_instance_id: Some("i1".to_string()),
      },
    )
    .await;
  assert!(response.success, "the delta applied: {response:?}");
}

/// The full identity state for the worker's address, as a triple of
/// (the live descriptor's root session id, its session file, the
/// persisted record's root session id) plus the binding table's
/// session id — every identity reader funnels through the same values.
async fn identity_state(
  supervisor: &Arc<Supervisor>,
) -> (
  Option<String>,
  Option<String>,
  Option<String>,
  Option<String>,
) {
  let resident = supervisor.registry.get("w-a").await.expect("resident");
  let (root_session_id, session_file) = {
    let descriptor = resident.descriptor.lock().await;
    (
      descriptor.root_session_id.clone(),
      descriptor.session_file.clone(),
    )
  };
  let persisted: Option<String> = std::fs::read_to_string(&resident.descriptor_path)
    .ok()
    .and_then(|content| serde_json::from_str::<DaemonWorkerDescriptor>(&content).ok())
    .and_then(|record| record.root_session_id);
  let binding = supervisor
    .session_bindings
    .binding_for("w-a")
    .and_then(|binding| binding.session_id.clone());
  (root_session_id, session_file, persisted, binding)
}

/// The expected (descriptor id, file, record id, binding id) for one
/// moved-to session.
fn expect_state(
  dir: &std::path::Path,
  session: &str,
  file: &str,
) -> (
  Option<String>,
  Option<String>,
  Option<String>,
  Option<String>,
) {
  let file = dir.join(file).to_string_lossy().to_string();
  (
    Some(session.to_string()),
    Some(file),
    Some(session.to_string()),
    Some(session.to_string()),
  )
}

/// FINDING 1's pin: successive root-slot swaps (the A → B → A chain a
/// fork/switch sequence produces) land the identity on the FINAL row —
/// an older follow never persists over a newer one — and a CONCURRENT
/// burst of swaps converges on whatever row the roster accepted last,
/// with the descriptor, the persisted record, and the binding all
/// naming the same session.
#[tokio::test]
async fn successive_swaps_land_the_identity_on_the_final_row() {
  let dir = std::env::temp_dir().join(format!("pa-root-id-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let supervisor = supervisor_with_movable_worker(&dir).await;

  // A → B: each accepted row moves the whole triple.
  drive_delta(&supervisor, swap_summary(&dir, "sA", "a.jsonl"), 1).await;
  assert_eq!(
    identity_state(&supervisor).await,
    expect_state(&dir, "sA", "a.jsonl"),
    "the first swap moved the descriptor, the record, and the binding"
  );
  drive_delta(&supervisor, swap_summary(&dir, "sB", "b.jsonl"), 2).await;
  assert_eq!(
    identity_state(&supervisor).await,
    expect_state(&dir, "sB", "b.jsonl"),
    "the second swap moved the whole triple"
  );

  // The A → B → A chain: the final row wins, and no older follow can
  // overwrite it afterwards.
  drive_delta(&supervisor, swap_summary(&dir, "sA", "a.jsonl"), 3).await;
  assert_eq!(
    identity_state(&supervisor).await,
    expect_state(&dir, "sA", "a.jsonl"),
    "the return swap landed on the final row"
  );

  let burst = tokio::join!(
    drive_delta(&supervisor, swap_summary(&dir, "sF1", "f1.jsonl"), 4),
    drive_delta(&supervisor, swap_summary(&dir, "sF2", "f2.jsonl"), 5),
    drive_delta(&supervisor, swap_summary(&dir, "sF1", "f1.jsonl"), 6),
  );
  let _ = burst;
  let (roster_session, roster_file) = {
    let roster = supervisor.roster.lock().unwrap();
    let entry = roster
      .by_active_session_id("w-a")
      .expect("the worker's root row");
    (
      entry.summary["sessionId"].as_str().unwrap().to_string(),
      entry.summary["sessionFile"].as_str().unwrap().to_string(),
    )
  };
  let (root_session_id, session_file, persisted, binding) = identity_state(&supervisor).await;
  assert_eq!(
    root_session_id.as_deref(),
    Some(roster_session.as_str()),
    "the descriptor names the roster's final row (the values print above)"
  );
  assert_eq!(session_file.as_deref(), Some(roster_file.as_str()));
  assert_eq!(persisted.as_deref(), Some(roster_session.as_str()));
  assert_eq!(binding.as_deref(), Some(roster_session.as_str()));
  let _ = std::fs::remove_dir_all(&dir);
}

/// FINDING 3's pin: a failed durable-record write leaves the LIVE
/// routing on the moved identity and marks the transition unresolved;
/// the next roster write repairs the record from the live state. The
/// restart edge is covered by the boot reconciliation (the e2e restart
/// pin): the boot paths pull the live state before the routing opens,
/// so the stale persisted record never serves.
#[tokio::test]
async fn a_failed_identity_persist_is_repaired_by_the_next_roster_write() {
  let dir = std::env::temp_dir().join(format!("pa-root-id-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let supervisor = supervisor_with_movable_worker(&dir).await;
  let resident = supervisor.registry.get("w-a").await.expect("resident");

  // The record path cannot take a file: the atomic write's rename
  // onto a directory fails deterministically.
  std::fs::remove_file(&resident.descriptor_path).ok();
  std::fs::create_dir_all(&resident.descriptor_path).unwrap();

  drive_delta(&supervisor, swap_summary(&dir, "sA", "a.jsonl"), 1).await;
  assert_eq!(
    resident.descriptor.lock().await.root_session_id.as_deref(),
    Some("sA"),
    "the live descriptor moved even though the record write failed"
  );
  assert!(
    resident.identity_persist_pending(),
    "the unresolved persist is marked for repair"
  );
  assert!(
    supervisor
      .session_bindings
      .binding_for("w-a")
      .is_some_and(|binding| binding.session_id.as_deref() == Some("sA")),
    "the binding follows the live identity (the routing is correct while the record lags)"
  );
  let pending = crate::descriptor::read_identity_pending(&resident.descriptor_path)
    .expect("the durable pending landed");
  assert_eq!(pending.0, "sA");
  assert_eq!(
    pending.1,
    dir.join("a.jsonl").to_string_lossy().to_string(),
    "the double-failed persist durably recorded the moved-to identity beside the record"
  );

  std::fs::remove_dir_all(&resident.descriptor_path).unwrap();
  drive_delta(&supervisor, swap_summary(&dir, "sA", "a.jsonl"), 2).await;
  assert!(
    !resident.identity_persist_pending(),
    "the repair cleared the marker"
  );
  let record: DaemonWorkerDescriptor = serde_json::from_str(
    &std::fs::read_to_string(&resident.descriptor_path).expect("the repaired record"),
  )
  .expect("the record parses");
  assert_eq!(record.root_session_id.as_deref(), Some("sA"));
  assert_eq!(
    record.session_file.as_deref(),
    Some(dir.join("a.jsonl").to_string_lossy().to_string().as_str())
  );
  assert!(
    crate::descriptor::read_identity_pending(&resident.descriptor_path).is_none(),
    "the repair removed the pending side record"
  );
  let _ = std::fs::remove_dir_all(&dir);
}

/// The durable pending across a restart (the bot-wave finding): the
/// record's persist failed on both attempts, so the side record
/// carries the moved-to identity — a boot reading the STALE record
/// applies the pending identity BEFORE any routing or relaunch can
/// act on it, and retries the record's persist: the routing serves
/// the moved identity, never the superseded one, and the side record
/// dies with the repair.
#[tokio::test]
async fn a_durable_pending_moves_the_boot_identity_before_any_routing() {
  let dir = std::env::temp_dir().join(format!("pa-root-id-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let supervisor = supervisor_with_movable_worker(&dir).await;
  let resident = supervisor.registry.get("w-a").await.expect("resident");

  // The double-failed persist leaves the durable pending beside the
  // stale record.
  std::fs::remove_file(&resident.descriptor_path).ok();
  std::fs::create_dir_all(&resident.descriptor_path).unwrap();
  drive_delta(&supervisor, swap_summary(&dir, "sA", "a.jsonl"), 1).await;
  assert!(
    resident.identity_persist_pending(),
    "the in-memory marker armed"
  );
  assert!(
    crate::descriptor::read_identity_pending(&resident.descriptor_path).is_some(),
    "the side record landed"
  );

  std::fs::remove_dir_all(&resident.descriptor_path).unwrap();
  let stale_record = std::fs::read_to_string(dir.join("stale.json"))
    .ok()
    .unwrap_or_else(|| {
      // The fixture's stale record: the original identity
      // (s0 / s0.jsonl) the restart must not serve.
      serde_json::json!({
          "version": 2,
          "workerId": "w-a",
          "pid": 0,
          "socketPath": "/tmp/none.sock",
          "recoveryJournalPath": "/tmp/none.jsonl",
          "supervisorSocketPath": "/tmp/none.sock",
          "authenticationToken": "token-a",
          "rootActiveSessionId": "w-a",
          "rootSessionId": "s0",
          "sessionFile": dir.join("s0.jsonl").to_string_lossy(),
          "createdAt": "2026-09-30T00:00:00Z",
          "updatedAt": "2026-09-30T00:00:00Z",
          "lifecycle": "ready",
          "createCommand": { "sessionPath": dir.join("s0.jsonl").to_string_lossy() },
          "consecutiveFailures": 0,
      })
      .to_string()
    });
  std::fs::write(&resident.descriptor_path, &stale_record).unwrap();
  supervisor.apply_identity_pending(&resident).await;
  let (root_session_id, session_file) = {
    let descriptor = resident.descriptor.lock().await;
    (
      descriptor.root_session_id.clone(),
      descriptor.session_file.clone(),
    )
  };
  assert_eq!(
    root_session_id.as_deref(),
    Some("sA"),
    "the boot applies the moved-to identity, never the superseded one"
  );
  assert_eq!(
    session_file.as_deref(),
    Some(dir.join("a.jsonl").to_string_lossy().to_string().as_str())
  );
  assert!(
    crate::descriptor::read_identity_pending(&resident.descriptor_path).is_none(),
    "the boot's repair removed the side record"
  );
  assert!(
    !resident.identity_persist_pending(),
    "the repair cleared the marker"
  );
  let record: DaemonWorkerDescriptor =
    serde_json::from_str(&std::fs::read_to_string(&resident.descriptor_path).unwrap()).unwrap();
  assert_eq!(record.root_session_id.as_deref(), Some("sA"));

  let mut newer = record.clone();
  newer.updated_at = crate::util::now_iso();
  std::fs::write(
    &resident.descriptor_path,
    serde_json::to_string(&newer).unwrap(),
  )
  .unwrap();
  crate::descriptor::write_identity_pending(
    &resident.descriptor_path,
    "sOld",
    &dir.join("old.jsonl").to_string_lossy(),
    "2020-01-01T00:00:00.000Z",
  )
  .unwrap();
  supervisor.apply_identity_pending(&resident).await;
  let (root_session_id, session_file) = {
    let descriptor = resident.descriptor.lock().await;
    (
      descriptor.root_session_id.clone(),
      descriptor.session_file.clone(),
    )
  };
  assert_eq!(
    root_session_id.as_deref(),
    Some("sA"),
    "the newer persisted identity wins over an older pending"
  );
  assert_eq!(
    session_file.as_deref(),
    Some(dir.join("a.jsonl").to_string_lossy().to_string().as_str())
  );
  assert!(
    crate::descriptor::read_identity_pending(&resident.descriptor_path).is_none(),
    "the obsolete pending is cleared, not applied"
  );

  let equal_stamped = newer.updated_at.clone();
  {
    let mut descriptor = resident.descriptor.lock().await;
    descriptor.updated_at = equal_stamped.clone();
  }
  crate::descriptor::write_identity_pending(
    &resident.descriptor_path,
    "sOld",
    &dir.join("old.jsonl").to_string_lossy(),
    &equal_stamped,
  )
  .unwrap();
  supervisor.apply_identity_pending(&resident).await;
  let root_session_id = resident.descriptor.lock().await.root_session_id.clone();
  assert_eq!(
    root_session_id.as_deref(),
    Some("sA"),
    "an equal-timestamp pending never rolls the record back"
  );
  assert!(
    crate::descriptor::read_identity_pending(&resident.descriptor_path).is_none(),
    "the equal-timestamp pending is cleared, not applied"
  );
  let _ = std::fs::remove_dir_all(&dir);
}

/// A subagent/child roster delta never lifts the root's boot
/// reconciliation quarantine (the bot-wave finding): the child's
/// summary rows key under its own address, so the root's follow
/// answers false — only the root's own roster write (or the
/// reconciliation pull) lifts the fence.
#[tokio::test]
async fn a_child_roster_delta_never_lifts_the_root_quarantine() {
  let dir = std::env::temp_dir().join(format!("pa-root-id-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let supervisor = supervisor_with_movable_worker(&dir).await;
  let resident = supervisor.registry.get("w-a").await.expect("resident");
  resident.mark_identity_quarantined();
  assert!(resident.identity_quarantined());

  let child_summary = json!({
      "id": "child-1",
      "lifecycle": "live",
      "activity": "idle",
      "isSessionActive": false,
      "activeSessionId": "child-1",
      "sessionId": "s-child",
      "sessionFile": dir.join("c.jsonl").to_string_lossy(),
      "sessionName": "child",
      "cwd": dir.to_string_lossy(),
      "rlmDepth": 1,
      "runtimeKind": "subagent",
      "rlmChildId": "c1",
      "parentActiveSessionId": "w-a",
      "messageCount": 0,
      "attachedClients": 0,
      "thinkingLevel": "default",
      "workerState": "ready",
  });
  let response = supervisor
    .handle_worker_roster_delta(
      "d1",
      "worker_roster_delta",
      WorkerRosterDelta {
        worker_token: "token-a".to_string(),
        summary: child_summary,
        removed: Vec::new(),
        sequence: Some(1),
        worker_instance_id: Some("i1".to_string()),
      },
    )
    .await;
  assert!(response.success, "the child delta applied: {response:?}");
  assert!(
    resident.identity_quarantined(),
    "a child delta never lifts the root's quarantine"
  );

  // The root's own roster write lifts the fence.
  drive_delta(&supervisor, swap_summary(&dir, "sA", "a.jsonl"), 2).await;
  assert!(
    !resident.identity_quarantined(),
    "the root's own write lifts the quarantine"
  );
  let _ = std::fs::remove_dir_all(&dir);
}

/// FINDING 4's pin: a `noSession` worker that moved onto a persisted
/// file must drop the in-memory flag with the path — the durable
/// create command the relaunch replays never carries the
/// `noSession`+`sessionPath` combination the worker's create refuses.
#[tokio::test]
async fn a_path_backed_replacement_clears_the_no_session_replay_flag() {
  let dir = std::env::temp_dir().join(format!("pa-root-id-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let supervisor = Arc::new(
    Supervisor::new(crate::supervisor::SupervisorOptions {
      socket_path: dir.join("daemon.sock"),
      agent_dir: dir.join("agent"),
    })
    .expect("supervisor"),
  );
  let descriptor: DaemonWorkerDescriptor = serde_json::from_value(json!({
      "version": 2,
      "workerId": "w-a",
      "pid": 0,
      "socketPath": "/tmp/none.sock",
      "recoveryJournalPath": "/tmp/none.jsonl",
      "supervisorSocketPath": "/tmp/none.sock",
      "authenticationToken": "token-a",
      "rootActiveSessionId": "w-a",
      "createdAt": "2026-09-30T00:00:00Z",
      "updatedAt": "2026-09-30T00:00:00Z",
      "lifecycle": "ready",
      "createCommand": { "noSession": true },
      "consecutiveFailures": 0,
  }))
  .expect("descriptor");
  supervisor
    .registry
    .insert(ResidentWorker::new(
      "w-a".to_string(),
      descriptor,
      dir.join("w-a.json"),
    ))
    .await;

  drive_delta(&supervisor, swap_summary(&dir, "sA", "a.jsonl"), 1).await;
  let resident = supervisor.registry.get("w-a").await.expect("resident");
  let (session_path, no_session) = {
    let descriptor = resident.descriptor.lock().await;
    (
      descriptor.create_command.session_path.clone(),
      descriptor.create_command.no_session,
    )
  };
  assert_eq!(
    session_path.as_deref(),
    Some(dir.join("a.jsonl").to_string_lossy().to_string().as_str())
  );
  assert_eq!(
    no_session, None,
    "the replay command drops the in-memory flag with the path"
  );
  let _ = std::fs::remove_dir_all(&dir);
}
/// The boot-reconciliation quarantine pin (the final review finding): a
/// resident whose boot reconciliation pull failed — a timeout is not
/// proof the worker is dead — never serves ANY identity route on the
/// unreconciled persisted record: the selector resolution, the stale
/// file-stem selector, and the by-file reuse all refuse. The worker's
/// own roster push (the live word, no command channel needed) carries
/// the identity follow, reconciles the identity, and opens the
/// routing — on the reconciled identity, never the persisted one.
#[tokio::test]
async fn a_quarantined_resident_never_serves_until_the_live_word_lands() {
  let dir = std::env::temp_dir().join(format!("pa-root-id-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let supervisor = supervisor_with_movable_worker(&dir).await;
  let resident = supervisor.registry.get("w-a").await.expect("resident");
  let stale_file = dir.join("s0.jsonl").to_string_lossy().to_string();

  // The boot outcome: the reconciliation pull refused (the resident
  // has no worker channel), the quarantine fenced it.
  assert!(
    !supervisor.refresh_roster_entry(&resident).await,
    "the pull refuses on the channel-less resident"
  );
  resident.mark_identity_quarantined();
  assert!(resident.identity_quarantined());

  assert!(
    supervisor.resolve_session("w-a").await.is_err(),
    "the quarantined address never resolves"
  );
  assert!(
    supervisor.resolve_session("s0").await.is_err(),
    "the stale persisted file stem never resolves"
  );
  assert!(
    supervisor
      .registry
      .find_by_session_file(&stale_file)
      .await
      .is_none(),
    "the stale persisted file never reuses the quarantined worker"
  );

  // THE LIVE WORD: the worker's own roster push (the delta path —
  // no command channel involved) carries the identity follow.
  drive_delta(&supervisor, swap_summary(&dir, "sA", "a.jsonl"), 1).await;
  assert!(
    !resident.identity_quarantined(),
    "the accepted roster write cleared the quarantine"
  );

  // THE ROUTING OPENS on the reconciled identity.
  let resolved = supervisor
    .resolve_session("w-a")
    .await
    .expect("the address resolves once reconciled");
  let (root_session_id, session_file) = {
    let descriptor = resolved.descriptor.lock().await;
    (
      descriptor.root_session_id.clone(),
      descriptor.session_file.clone(),
    )
  };
  assert_eq!(root_session_id.as_deref(), Some("sA"));
  assert_eq!(
    session_file.as_deref(),
    Some(dir.join("a.jsonl").to_string_lossy().to_string().as_str())
  );
  let reconciled_file = dir.join("a.jsonl").to_string_lossy().to_string();
  assert!(
    supervisor
      .registry
      .find_by_session_file(&reconciled_file)
      .await
      .is_some(),
    "the reconciled file reuses the worker"
  );
  assert!(
    supervisor.resolve_session("s0").await.is_err(),
    "the superseded persisted stem stays unresolvable"
  );
  let _ = std::fs::remove_dir_all(&dir);
}
