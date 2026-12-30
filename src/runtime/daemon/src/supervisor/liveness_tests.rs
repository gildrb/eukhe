use std::sync::Arc;

use eukhe_types::daemon::{DaemonWorkerDescriptor, WorkerLiveness};
use serde_json::json;

use crate::supervisor::registry::ResidentWorker;
use crate::supervisor::{Supervisor, SupervisorOptions};

fn resident(worker_id: &str, pid: u32) -> Arc<ResidentWorker> {
  let descriptor: DaemonWorkerDescriptor = serde_json::from_value(json!({
      "version": 2,
      "workerId": worker_id,
      "pid": pid,
      "processStartId": crate::lease::get_process_start_id(pid),
      "socketPath": "/tmp/none.sock",
      "recoveryJournalPath": "/tmp/none.jsonl",
      "supervisorSocketPath": "/tmp/none.sock",
      "authenticationToken": "test",
      "rootActiveSessionId": worker_id,
      "createdAt": "t",
      "updatedAt": "t",
      "lifecycle": "ready",
      "createCommand": {},
      "consecutiveFailures": 0,
  }))
  .expect("descriptor");
  ResidentWorker::new(
    worker_id.to_string(),
    descriptor,
    std::path::PathBuf::from("/tmp/none.descriptor.json"),
  )
}

async fn verdict(supervisor: &Supervisor, selector: &str) -> WorkerLiveness {
  let response = supervisor
    .handle_get_worker_liveness("l-1", "get_worker_liveness", selector)
    .await;
  assert!(response.success, "{response:?}");
  serde_json::from_value(response.data.expect("data")["liveness"].clone()).expect("typed verdict")
}

/// The verdict follows the worker process: a live pid is `Live` however
/// its routes fare, a dead one is `Recovering` while the supervisor
/// still owns its relaunch and `Gone` once it stopped, and a session no
/// resident hosts is `Gone`.
#[tokio::test]
async fn the_verdict_follows_the_worker_process() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = Supervisor::new(SupervisorOptions {
    socket_path: dir.path().join("daemon.sock"),
    agent_dir: dir.path().join("agent"),
  })
  .expect("supervisor");
  let mut worker = std::process::Command::new("sleep")
    .arg("30")
    .spawn()
    .expect("spawn a stand-in worker process");
  let live = resident("w-live", worker.id());
  supervisor.registry.insert(Arc::clone(&live)).await;
  assert_eq!(verdict(&supervisor, "w-live").await, WorkerLiveness::Live);

  worker.kill().expect("kill the stand-in");
  worker.wait().expect("reap the stand-in");
  assert_eq!(
    verdict(&supervisor, "w-live").await,
    WorkerLiveness::Recovering
  );
  live.note_retired();
  assert_eq!(verdict(&supervisor, "w-live").await, WorkerLiveness::Gone);
  assert_eq!(
    verdict(&supervisor, "no-such-session").await,
    WorkerLiveness::Gone
  );
}
