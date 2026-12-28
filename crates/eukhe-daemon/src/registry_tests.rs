use super::*;
use serde_json::Map;

fn resident(worker_id: &str) -> Arc<ResidentWorker> {
  ResidentWorker::new(
    worker_id.to_string(),
    DaemonWorkerDescriptor {
      version: 2,
      worker_id: worker_id.to_string(),
      pid: 1,
      process_start_id: None,
      socket_path: "/w.sock".to_string(),
      recovery_journal_path: "/w.jsonl".to_string(),
      orphan_process_journal_path: None,
      supervisor_socket_path: "/s.sock".to_string(),
      authentication_token: "t".to_string(),
      worker_instance_id: None,
      root_active_session_id: worker_id.to_string(),
      owner_client_id: None,
      root_session_id: None,
      session_file: Some("/sessions/some-session.jsonl".to_string()),
      session_dir: None,
      created_at: "t".to_string(),
      updated_at: "t".to_string(),
      lifecycle: eukhe_types::daemon::DaemonWorkerLifecycle::Ready,
      create_command: eukhe_types::daemon::DurableDaemonCreateCommand {
        session_path: None,
        no_session: None,
        rest: Map::default(),
      },
      consecutive_failures: 0,
      stop_requested_at: None,
      archive_on_stop: None,
      last_failure_at: None,
      last_error: None,
      rest: Map::default(),
    },
    PathBuf::from("/d.json"),
  )
}

fn registration(worker_id: &str) -> WorkerRegistration {
  WorkerRegistration {
    active_session_id: worker_id.to_string(),
    session_id: Some("session-uuid".to_string()),
    socket_path: "/w.sock".to_string(),
    worker_instance_id: Some("inst".to_string()),
    pid: 7,
  }
}

#[tokio::test]
async fn registrations_bump_epoch_and_records_survive_removal() {
  let registry = SessionRegistry::new();
  let worker = resident("abc123def456");
  registry.insert(Arc::clone(&worker)).await;
  let first = registry
    .record_registration(registration("abc123def456"))
    .await;
  assert_eq!(first.epoch, 1);
  registry.remove("abc123def456").await;
  let second = registry
    .record_registration(registration("abc123def456"))
    .await;
  assert_eq!(second.epoch, 2);
  assert!(registry.get("abc123def456").await.is_none());
}

#[test]
fn selector_rejects_empty_suffix_and_candidate() {
  assert!(!selector_matches("", "abc"));
  assert!(!selector_matches("abc", ""));
  assert!(!selector_matches("", ""));
  assert!(selector_matches("abc123", "123"));
}

#[tokio::test]
async fn resolve_by_suffix_and_name() {
  let dir = tempfile::TempDir::new().expect("agent directory");
  let supervisor = crate::supervisor::Supervisor::new(crate::supervisor::SupervisorOptions {
    socket_path: dir.path().join("daemon.sock"),
    agent_dir: dir.path().join("agent"),
  })
  .expect("supervisor");
  let named = resident("aaa111bbb222");
  {
    let mut descriptor = named.descriptor.lock().await;
    descriptor
      .create_command
      .rest
      .insert("name".to_string(), Value::from("faux"));
  }
  supervisor.registry.insert(named).await;
  supervisor.registry.insert(resident("ccc333ddd444")).await;
  let by_suffix = supervisor
    .resolve_session("bbb222")
    .await
    .expect("suffix matches");
  assert_eq!(by_suffix.worker_id, "aaa111bbb222");
  let by_name = supervisor
    .resolve_session("faux")
    .await
    .expect("name matches");
  assert_eq!(by_name.worker_id, "aaa111bbb222");
  assert!(supervisor.resolve_session("zzz").await.is_err());
  for worker in ["aaa111bbb222", "ccc333ddd444"] {
    supervisor.write_roster_summary(
      &serde_json::json!({"activeSessionId":worker, "sessionId":worker, "sessionName":"restored"}),
      Some(worker),
    );
  }
  assert!(supervisor.resolve_session("faux").await.is_err());
  let Err(error) = supervisor.resolve_session("restored").await else {
    panic!("a duplicate name selected one worker");
  };
  let message = error.to_string();
  assert!(message.contains("aaa111bbb222 (restored)"), "{message}");
  assert!(message.contains("ccc333ddd444 (restored)"), "{message}");
  supervisor.write_roster_summary(
    &serde_json::json!({"activeSessionId":"aaa111bbb222", "sessionId":"aaa111bbb222"}),
    Some("aaa111bbb222"),
  );
  assert!(supervisor.resolve_session("faux").await.is_err());
  let current = supervisor
    .resolve_session("restored")
    .await
    .expect("unique live name");
  assert_eq!(current.worker_id, "ccc333ddd444");
}

#[tokio::test]
async fn forget_drops_registration_and_adoption_gate() {
  let registry = SessionRegistry::new();
  registry.insert(resident("abc123def456")).await;
  let guard = registry.adoption_guard("abc123def456").await;
  drop(guard);
  registry
    .record_registration(registration("abc123def456"))
    .await;
  registry.forget("abc123def456").await;
  // Long-lived supervisors must not accumulate one map entry per
  // session ever created: a terminal kill forgets the bookkeeping.
  assert!(registry.registrations.lock().await.is_empty());
  assert!(registry.adoption_locks.lock().await.is_empty());
  // A forgotten worker re-registering is epoch 1 again: it is
  // unknown to this supervisor until re-adopted.
  let record = registry
    .record_registration(registration("abc123def456"))
    .await;
  assert_eq!(record.epoch, 1);
}

/// On a paused clock: tokio time advances only while every task is
/// parked, so the second claim's 10 ms and the first holder's 50 ms
/// fire in order — a descheduled test thread can no longer find both
/// timers expired and let the holder release before the second claim.
#[tokio::test(start_paused = true)]
async fn adoption_guard_serializes_same_worker() {
  let registry = Arc::new(SessionRegistry::new());
  let first = {
    let registry = Arc::clone(&registry);
    tokio::spawn(async move {
      let _guard = registry.adoption_guard("w1").await;
      tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    })
  };
  tokio::time::sleep(std::time::Duration::from_millis(10)).await;
  let started = tokio::time::Instant::now();
  let _guard = registry.adoption_guard("w1").await;
  assert!(
    started.elapsed() >= std::time::Duration::from_millis(30),
    "second guard waited for the first"
  );
  let _ = first.await;
}

#[tokio::test]
async fn an_older_catalog_read_never_poisons_the_stored_snapshot() {
  use serde_json::json;

  let worker = resident("poison");
  worker
    .store_heartbeat_snapshot(vec![json!({"job": {"id": "first"}})], 5)
    .await;
  worker
    .store_heartbeat_snapshot(vec![json!({"job": {"id": "second"}})], 6)
    .await;
  // A late read that captured generation 5 returning after the
  // generation-6 store must not retag the newer snapshot as stale.
  worker
    .store_heartbeat_snapshot(vec![json!({"job": {"id": "late"}})], 5)
    .await;
  let snapshot = worker.heartbeat_snapshot.lock().await.clone();
  assert_eq!(
    snapshot,
    Some(WorkerHeartbeatSnapshot {
      rows: vec![json!({"job": {"id": "second"}})],
      generation: 6,
    })
  );
  // A read in the stored generation refreshes the rows.
  worker
    .store_heartbeat_snapshot(vec![json!({"job": {"id": "refreshed"}})], 6)
    .await;
  let snapshot = worker.heartbeat_snapshot.lock().await.clone();
  assert_eq!(
    snapshot,
    Some(WorkerHeartbeatSnapshot {
      rows: vec![json!({"job": {"id": "refreshed"}})],
      generation: 6,
    })
  );
}
