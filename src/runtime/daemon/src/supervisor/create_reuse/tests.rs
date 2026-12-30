use super::*;

#[test]
fn reuse_rejects_a_worker_that_changed_to_a_different_file_with_the_same_id() -> Result<()> {
  let home = tempfile::tempdir()?;
  let path = home.path().join("saved");
  let alias = home.path().join("alias");
  std::fs::create_dir(&path)?;
  std::os::unix::fs::symlink(&path, &alias)?;
  let expected = path.to_string_lossy();
  let other = home.path().join("other/saved");
  let summary = json!({"sessionId":"saved","sessionFile":alias});
  let ReuseAnswer::Summary(same) = checked_summary(&expected, summary.clone())? else {
    bail!("a symlink to the same session lost the binding");
  };
  assert_eq!(same, summary);
  assert!(checked_summary(&expected, json!({"sessionId":"saved","sessionFile":other})).is_err());
  assert!(checked_summary(&expected, json!({"sessionId":"saved"})).is_err());
  Ok(())
}

fn resident_with(
  owner_client_id: Option<&str>,
  root_active_session_id: &str,
) -> Arc<ResidentWorker> {
  let descriptor: eukhe_types::daemon::DaemonWorkerDescriptor =
    serde_json::from_value(serde_json::json!({
        "version": 2,
        "workerId": "w-1",
        "pid": 0,
        "socketPath": "/tmp/none.sock",
        "recoveryJournalPath": "/tmp/none.jsonl",
        "supervisorSocketPath": "/tmp/none.sock",
        "authenticationToken": "test",
        "rootActiveSessionId": root_active_session_id,
        "ownerClientId": owner_client_id,
        "createdAt": "2026-09-23T00:00:00Z",
        "updatedAt": "2026-09-23T00:00:00Z",
        "lifecycle": "ready",
        "createCommand": {},
        "consecutiveFailures": 0,
    }))
    .expect("descriptor");
  ResidentWorker::new(
    "w-1".to_string(),
    descriptor,
    std::path::PathBuf::from("/tmp/none"),
  )
}

/// TS `assertWorkerCreateOwner`: a client-owned create over a worker
/// another client owns rejects with the LIVE binding's active id —
/// never a stale lease id.
#[tokio::test]
async fn a_client_owned_create_names_the_live_binding_on_owner_conflicts() {
  let resident = resident_with(Some("daemon-tui:1"), "live-id");
  let conflict = client_owned_conflict(
    &resident,
    Some(DaemonSessionLifecycle::ClientOwned),
    "daemon-tui:2",
    "/sessions/s.jsonl",
  )
  .await
  .expect("the owner conflict rejects");
  assert_eq!(
    conflict,
    "Session is already active in live-id: /sessions/s.jsonl"
  );
}

/// The plain open a pane sends (no `lifecycle`) is never exclusive:
/// the live worker answers it whatever client created it.
#[tokio::test]
async fn a_plain_create_never_conflicts_on_ownership() {
  let resident = resident_with(Some("daemon-tui:1"), "live-id");
  assert!(
    client_owned_conflict(&resident, None, "daemon-tui:2", "/s.jsonl")
      .await
      .is_none()
  );
}

/// The owning client's own re-open (TS: a client-owned create whose
/// owner matches) reuses the worker.
#[tokio::test]
async fn the_owning_clients_reopen_reuses() {
  let resident = resident_with(Some("daemon-tui:1"), "live-id");
  assert!(client_owned_conflict(
    &resident,
    Some(DaemonSessionLifecycle::ClientOwned),
    "daemon-tui:1",
    "/s.jsonl"
  )
  .await
  .is_none());
}

/// A worker with no owner stamp (an adopted worker) is reusable by a
/// client-owned create too.
#[tokio::test]
async fn an_unowned_worker_is_reusable() {
  let resident = resident_with(None, "live-id");
  assert!(client_owned_conflict(
    &resident,
    Some(DaemonSessionLifecycle::ClientOwned),
    "daemon-tui:2",
    "/s.jsonl"
  )
  .await
  .is_none());
}

/// An adopted worker (pid 0) is never "process alive": its file is
/// free for a launch even while its registration lingers.
#[tokio::test]
async fn an_unlaunched_registration_counts_as_dead() {
  let resident = resident_with(None, "live-id");
  assert!(!resident_process_alive(&resident).await);
}

fn resident_with_identity(pid: u64, start_id: Option<&str>) -> Arc<ResidentWorker> {
  let mut descriptor = serde_json::json!({
      "version": 2,
      "workerId": "w-1",
      "pid": pid,
      "socketPath": "/tmp/none.sock",
      "recoveryJournalPath": "/tmp/none.jsonl",
      "supervisorSocketPath": "/tmp/none.sock",
      "authenticationToken": "test",
      "rootActiveSessionId": "live-id",
      "ownerClientId": serde_json::Value::Null,
      "createdAt": "2026-09-23T00:00:00Z",
      "updatedAt": "2026-09-23T00:00:00Z",
      "lifecycle": "ready",
      "createCommand": {},
      "consecutiveFailures": 0,
  });
  if let Some(start_id) = start_id {
    descriptor["processStartId"] = serde_json::json!(start_id);
  }
  ResidentWorker::new(
    "w-1".to_string(),
    serde_json::from_value(descriptor).expect("descriptor"),
    std::path::PathBuf::from("/tmp/none"),
  )
}

/// The spawn path's captured pair (pid + the holder's own start id,
/// `getProcessStartId(childPid)`) keeps a live holder alive.
#[tokio::test]
async fn the_spawned_identity_keeps_a_live_holder_alive() {
  let pid = std::process::id();
  let start_id = crate::lease::get_process_start_id(pid);
  let resident = resident_with_identity(u64::from(pid), start_id.as_deref());
  assert!(resident_process_alive(&resident).await);
}

/// A recycled pid is a DIFFERENT process: the descriptor still
/// answers with the original holder's start id, so the resident
/// counts as dead instead of waiting out the settle budget.
#[tokio::test]
async fn a_recycled_pid_counts_as_dead() {
  let pid = std::process::id();
  let resident = resident_with_identity(u64::from(pid), Some("1/1"));
  assert!(!resident_process_alive(&resident).await);
}

/// A pid the platform cannot answer for (no stored identity) counts
/// as alive: a possibly-live worker is never orphaned.
#[tokio::test]
async fn an_unverifiable_identity_counts_as_alive() {
  let pid = std::process::id();
  let resident = resident_with_identity(u64::from(pid), None);
  assert!(resident_process_alive(&resident).await);
}
