use std::sync::Arc;

use eukhe_types::daemon::{DaemonWorkerDescriptor, DaemonWorkerLifecycle};
use serde_json::json;

use crate::observation::supervisor_roster::WorkerRosterDelta;
use crate::supervisor::registry::ResidentWorker;
use crate::supervisor::Supervisor;

/// One supervisor with one registered resident whose persisted identity
/// (`s0` / `s0.jsonl`) the quarantine fence must never serve.
async fn supervisor_with_stale_identity(dir: &std::path::Path) -> Arc<Supervisor> {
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
  supervisor
    .registry
    .insert(ResidentWorker::new(
      "w-a".to_string(),
      descriptor,
      dir.join("w-a.json"),
    ))
    .await;
  supervisor
}

/// The boot-reconciliation quarantine fences the owned-session scan:
/// a `retry_worker`/`complete`/`promote` selector — the address OR the
/// OLD durable id — never reaches a live-but-unreconciled worker
/// (whose summary would name the wrong session, or whose relaunch
/// would replay the stale persisted create path). The live word
/// (the worker's own roster push) reconciles the identity and the
/// scan serves again — on the reconciled identity only.
#[tokio::test]
async fn the_owned_session_scan_refuses_a_quarantined_identity() {
  let dir = std::env::temp_dir().join(format!("pa-own-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let supervisor = supervisor_with_stale_identity(&dir).await;
  let resident = supervisor.registry.get("w-a").await.expect("resident");

  // The quarantined boot outcome: every owned-session selector
  // refuses — the address AND the stale persisted durable id.
  resident.mark_identity_quarantined();
  assert!(
    supervisor.resolve_retry_target("w-a").await.is_err(),
    "the quarantined address never serves the owned-session arms"
  );
  assert!(
    supervisor.resolve_retry_target("s0").await.is_err(),
    "the stale persisted durable id never reaches the worker"
  );

  // The live word: the worker's own roster push (no command
  // channel involved) reconciles the identity onto sA.
  let summary = json!({
      "id": "w-a",
      "lifecycle": "live",
      "activity": "idle",
      "isSessionActive": false,
      "activeSessionId": "w-a",
      "sessionId": "sA",
      "sessionFile": dir.join("a.jsonl").to_string_lossy(),
      "sessionName": "owned",
      "cwd": dir.to_string_lossy(),
      "rlmDepth": 0,
      "runtimeKind": "top-level",
      "messageCount": 1,
      "attachedClients": 0,
      "thinkingLevel": "default",
      "workerState": "ready",
  });
  let response = supervisor
    .handle_worker_roster_delta(
      "d",
      "worker_roster_delta",
      WorkerRosterDelta {
        worker_token: "token-a".to_string(),
        summary,
        removed: Vec::new(),
        sequence: Some(1),
        worker_instance_id: Some("i1".to_string()),
      },
    )
    .await;
  assert!(response.success, "the delta applied: {response:?}");

  let resolved = supervisor
    .resolve_retry_target("w-a")
    .await
    .expect("the address serves once reconciled");
  assert_eq!(
    resolved.descriptor.lock().await.root_session_id.as_deref(),
    Some("sA"),
    "the served identity is the reconciled one"
  );
  assert!(
    supervisor.resolve_retry_target("s0").await.is_err(),
    "the superseded durable id never resolves again"
  );
  let _ = std::fs::remove_dir_all(&dir);
}

/// A dropped worker connection leaves the writer channel installed, but
/// routing already knows the connection is gone. `retry_worker` must
/// relaunch the worker instead of reporting the stale channel ready.
#[tokio::test]
async fn a_disconnected_retry_relaunches_instead_of_trusting_the_installed_channel() {
  let dir = std::env::temp_dir().join(format!("pa-retry-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let supervisor = supervisor_with_stale_identity(&dir).await;
  let resident = supervisor.registry.get("w-a").await.expect("resident");
  let (cmd_tx, cmd_rx) = tokio::sync::mpsc::channel(1);
  let epoch = resident.note_connection_live();
  resident.install_command_channel(epoch, cmd_tx).await;
  resident.note_session_ready();
  resident.note_connection_lost(epoch);
  drop(cmd_rx);

  let result = supervisor.handle_retry_worker("w-a", "client").await;
  let response = crate::protocol::result_response(Some("retry-1"), "retry_worker", result);
  let (lines, stop) = crate::protocol::local_reply(&response);
  assert!(!stop);
  assert_eq!(
    lines[0].get("success"),
    Some(&json!(false)),
    "the failed relaunch surfaces its error: {lines:?}"
  );
  assert_eq!(
    resident.descriptor.lock().await.lifecycle,
    DaemonWorkerLifecycle::Recovering,
    "the failed relaunch leaves the worker recovering"
  );
  let _ = std::fs::remove_dir_all(&dir);
}
