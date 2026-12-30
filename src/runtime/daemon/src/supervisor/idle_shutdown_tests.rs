use std::sync::{Arc, Mutex, PoisonError};

use eukhe_platform::transport::TransportStream;
use eukhe_types::daemon::{DaemonErrorInfo, DaemonResponse, DaemonWorkerDescriptor};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

use super::{IdleShutdown, Ordering, Supervisor};
use crate::hosting::work_gate::{QuiesceAnswer, Work, WorkGate};
use crate::supervisor::registry::{ResidentWorker, WorkerReply, WorkerRequest};
use crate::supervisor::SupervisorOptions;

fn supervisor(dir: &std::path::Path) -> Arc<Supervisor> {
  Arc::new(
    Supervisor::new(SupervisorOptions {
      socket_path: dir.join("daemon.sock"),
      agent_dir: dir.join("agent"),
    })
    .expect("supervisor"),
  )
}

/// A registered resident with a live command channel: the receiver
/// gets every command routed to it.
async fn faux_resident(
  supervisor: &Supervisor,
) -> (
  Arc<ResidentWorker>,
  tokio::sync::mpsc::Receiver<WorkerRequest>,
) {
  let descriptor: DaemonWorkerDescriptor = serde_json::from_value(serde_json::json!({
      "version": 2,
      "workerId": "w-faux",
      "pid": 0,
      "socketPath": "/tmp/none.sock",
      "recoveryJournalPath": "/tmp/none.jsonl",
      "supervisorSocketPath": "/tmp/none.sock",
      "authenticationToken": "test",
      "rootActiveSessionId": "w-faux",
      "createdAt": "2026-10-19T00:00:00Z",
      "updatedAt": "2026-10-19T00:00:00Z",
      "lifecycle": "ready",
      "createCommand": {},
      "consecutiveFailures": 0,
  }))
  .expect("descriptor");
  let resident = ResidentWorker::new(
    "w-faux".to_string(),
    descriptor,
    std::path::PathBuf::from("/tmp/none.descriptor.json"),
  );
  let (cmd_tx, cmd_rx) = tokio::sync::mpsc::channel::<WorkerRequest>(16);
  *resident.cmd_tx.lock().await = Some(cmd_tx);
  supervisor.registry.insert(Arc::clone(&resident)).await;
  (resident, cmd_rx)
}

/// A resident whose worker is faux: it answers `worker_quiesce` with a
/// real [`WorkGate`] over the session's `work`, answers every other
/// command with success, and records the command types it received.
async fn faux_worker(supervisor: &Supervisor, work: Arc<Mutex<Work>>) -> Arc<Mutex<Vec<String>>> {
  let (resident, mut cmd_rx) = faux_resident(supervisor).await;
  let seen = Arc::new(Mutex::new(Vec::new()));
  let record = Arc::clone(&seen);
  tokio::spawn(async move {
    let mut gate = WorkGate::default();
    while let Some(request) = cmd_rx.recv().await {
      let success = match request.command_type.as_str() {
        "worker_quiesce" => {
          let work = *work.lock().unwrap_or_else(PoisonError::into_inner);
          gate.quiesce(work) == QuiesceAnswer::Quiesced
        }
        "worker_release" => {
          gate.release();
          true
        }
        _ => true,
      };
      let response = if success {
        crate::protocol::response_success(None, &request.command_type, None)
      } else {
        crate::protocol::response_failure(None, &request.command_type, "busy", None)
      };
      record
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(request.command_type.clone());
      if let Some(reply) = resident.pending.lock().await.remove(&request.request_id) {
        let _ = reply.send(WorkerReply::Typed(response));
      }
    }
  });
  seen
}

/// Send `shutdown { ifIdle: true }` through a real client connection
/// (`handle_client`) and answer the response.
async fn idle_shutdown_over_the_wire(supervisor: &Arc<Supervisor>) -> DaemonResponse {
  let (server_side, client_side) = tokio::net::UnixStream::pair().expect("socket pair");
  {
    let supervisor = Arc::clone(supervisor);
    let stream: Box<dyn TransportStream> = Box::new(server_side);
    tokio::spawn(async move { supervisor.handle_client(stream).await });
  }
  let (client_read, mut client_write) = client_side.into_split();
  let mut client = BufReader::new(client_read);
  let mut hello = String::new();
  client.read_line(&mut hello).await.expect("hello line");
  let envelope = serde_json::json!({
      "type": "command",
      "id": "stop-1",
      "protocol": crate::protocol::current_protocol_info(),
      "command": {"type": "shutdown", "ifIdle": true},
  });
  client_write
    .write_all((envelope.to_string() + "\n").as_bytes())
    .await
    .expect("send the shutdown");
  loop {
    let mut line = String::new();
    client.read_line(&mut line).await.expect("a line");
    let value: serde_json::Value = serde_json::from_str(&line).expect("json line");
    if value["type"] == "response" {
      return serde_json::from_value(value).expect("a response");
    }
  }
}

/// F4: a run that started after the client last looked (between its
/// `list` and its shutdown) is never aborted. The supervisor itself
/// asks the worker, the worker answers busy, nothing stops, and the
/// worker's gate is released.
#[tokio::test]
async fn an_idle_shutdown_never_stops_a_run_that_started_after_the_client_looked() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = supervisor(dir.path());
  let work = Arc::new(Mutex::new(Work::Idle));
  let seen = faux_worker(&supervisor, Arc::clone(&work)).await;
  // The run starts after the client's look and before its shutdown.
  *work.lock().unwrap_or_else(PoisonError::into_inner) = Work::Ongoing;
  let response = idle_shutdown_over_the_wire(&supervisor).await;
  assert_eq!(
    response,
    DaemonResponse {
      id: Some("stop-1".to_string()),
      command: "shutdown".to_string(),
      success: false,
      data: None,
      error: Some("The daemon has work in flight; nothing was stopped".to_string()),
      error_info: Some(DaemonErrorInfo::DaemonBusy),
    }
  );
  assert!(!supervisor.shutting_down.load(Ordering::SeqCst));
  assert_eq!(
    *seen.lock().unwrap_or_else(PoisonError::into_inner),
    ["worker_quiesce", "worker_release"]
  );
}

/// When every worker is idle, the idle shutdown commits: every worker
/// was asked once and none was released (their gates stay closed for
/// the stop). The decision is driven directly: the stop pass itself is
/// the plain shutdown's, and a faux worker has no process to stop.
#[tokio::test]
async fn an_idle_shutdown_of_idle_workers_commits() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = supervisor(dir.path());
  let seen = faux_worker(&supervisor, Arc::new(Mutex::new(Work::Idle))).await;
  assert_eq!(
    supervisor.decide_idle_shutdown().await,
    IdleShutdown::Commit
  );
  assert_eq!(
    *seen.lock().unwrap_or_else(PoisonError::into_inner),
    ["worker_quiesce"]
  );
}

/// A worker launch in flight (its create replay may resume a run)
/// makes the idle shutdown busy; once it ended, the shutdown commits.
#[tokio::test]
async fn a_launch_in_flight_makes_an_idle_shutdown_busy() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = supervisor(dir.path());
  let launch = supervisor.replacement_gate.enter_launch().await;
  assert_eq!(supervisor.decide_idle_shutdown().await, IdleShutdown::Busy);
  drop(launch);
  assert_eq!(
    supervisor.decide_idle_shutdown().await,
    IdleShutdown::Commit
  );
}

/// A hung worker (it takes its commands and never answers) holds no
/// work unless its last pushed roster rows report some: with none
/// recorded the idle shutdown commits; with a turn recorded it is busy.
#[tokio::test(start_paused = true)]
async fn a_hung_worker_is_busy_only_with_recorded_work() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = supervisor(dir.path());
  let (_resident, _hung) = faux_resident(&supervisor).await;
  assert_eq!(
    supervisor.decide_idle_shutdown().await,
    IdleShutdown::Commit
  );
  supervisor.replacement_gate.open();
  let row = |busy: bool| {
    serde_json::json!({
        "id": "w-faux",
        "sessionId": "s-faux",
        "activeSessionId": "w-faux",
        "activity": if busy { "working" } else { "idle" },
        "isStreaming": busy,
        "isCompacting": false,
    })
  };
  supervisor
    .roster
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .write_summary(row(false), Some("w-faux"), None);
  assert_eq!(
    supervisor.decide_idle_shutdown().await,
    IdleShutdown::Commit
  );
  supervisor.replacement_gate.open();
  supervisor
    .roster
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .write_summary(row(true), Some("w-faux"), None);
  assert_eq!(supervisor.decide_idle_shutdown().await, IdleShutdown::Busy);
}

/// A worker that is not connected (stuck starting) holds no work
/// either: the idle shutdown commits.
#[tokio::test(start_paused = true)]
async fn a_worker_not_connected_holds_no_work() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = supervisor(dir.path());
  let (resident, _commands) = faux_resident(&supervisor).await;
  *resident.cmd_tx.lock().await = None;
  assert_eq!(
    supervisor.decide_idle_shutdown().await,
    IdleShutdown::Commit
  );
}
