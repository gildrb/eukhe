use super::*;
use crate::supervisor::SupervisorOptions;

#[tokio::test(start_paused = true)]
async fn stalled_shutdown_response_cannot_hold_the_stop_pass() {
  let dir = tempfile::TempDir::new().unwrap();
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).unwrap();
  let supervisor = Arc::new(
    Supervisor::new(SupervisorOptions {
      socket_path: dir.path().join("daemon.sock"),
      agent_dir,
    })
    .expect("supervisor"),
  );
  *supervisor.shutdown_owner.lock().unwrap() = Some("client-1".to_string());
  supervisor.shutting_down.store(true, Ordering::SeqCst);
  supervisor.schedule_shutdown_start("client-1".to_string());
  tokio::task::yield_now().await;
  assert!(!supervisor.accept_exit.load(Ordering::SeqCst));
  tokio::time::advance(SHUTDOWN_RESPONSE_GRACE).await;
  tokio::task::yield_now().await;
  assert!(supervisor.accept_exit.load(Ordering::SeqCst));
}

fn resident(
  descriptor_path: std::path::PathBuf,
) -> Arc<crate::supervisor::registry::ResidentWorker> {
  let descriptor = eukhe_types::daemon::DaemonWorkerDescriptor {
    version: 1,
    worker_id: "worker-1".to_string(),
    pid: 4242,
    process_start_id: None,
    socket_path: "/tmp/none.sock".to_string(),
    recovery_journal_path: "/tmp/none.jsonl".to_string(),
    orphan_process_journal_path: None,
    supervisor_socket_path: "/tmp/none.sock".to_string(),
    authentication_token: "token".to_string(),
    worker_instance_id: None,
    root_active_session_id: "worker-1".to_string(),
    owner_client_id: None,
    root_session_id: None,
    session_file: None,
    session_dir: None,
    created_at: "t".to_string(),
    updated_at: "t".to_string(),
    lifecycle: eukhe_types::daemon::DaemonWorkerLifecycle::Ready,
    create_command: eukhe_types::daemon::DurableDaemonCreateCommand {
      session_path: None,
      no_session: None,
      rest: serde_json::Map::default(),
    },
    consecutive_failures: 0,
    stop_requested_at: None,
    archive_on_stop: None,
    last_failure_at: None,
    last_error: None,
    rest: serde_json::Map::default(),
  };
  crate::supervisor::registry::ResidentWorker::new(
    "worker-1".to_string(),
    descriptor,
    descriptor_path,
  )
}

#[tokio::test(start_paused = true)]
async fn failed_stop_tombstone_keeps_registry_and_accept_loop_alive() {
  let dir = tempfile::TempDir::new().unwrap();
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).unwrap();
  let supervisor = Arc::new(
    Supervisor::new(SupervisorOptions {
      socket_path: dir.path().join("daemon.sock"),
      agent_dir,
    })
    .expect("supervisor"),
  );
  let descriptor_path = dir.path().join("worker.json");
  std::fs::create_dir_all(&descriptor_path).unwrap();
  let resident = resident(descriptor_path);
  supervisor.registry.insert(Arc::clone(&resident)).await;
  let mut shutdown = {
    let supervisor = Arc::clone(&supervisor);
    tokio::spawn(async move { supervisor.ensure_shutdown_started().await })
  };
  assert!(
    tokio::time::timeout(Duration::from_millis(50), &mut shutdown)
      .await
      .is_err(),
    "a failed tombstone keeps the shutdown pass retrying"
  );
  assert!(!supervisor.accept_exit.load(Ordering::SeqCst));
  assert!(supervisor.shutdown_started.load(Ordering::SeqCst));
  assert!(!resident.intentional_stop.load(Ordering::SeqCst));
  assert_eq!(supervisor.registry.list().await.len(), 1);
  let descriptor = resident.descriptor.lock().await;
  assert!(descriptor.stop_requested_at.is_none());
  assert!(descriptor.archive_on_stop.is_none());
  drop(descriptor);
  shutdown.abort();
}
