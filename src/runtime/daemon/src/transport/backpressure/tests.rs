use super::*;
use std::sync::Arc;

use crate::supervisor::registry::{ResidentWorker, WorkerRequest};
use crate::supervisor::{Supervisor, SupervisorOptions};
use eukhe_types::daemon::{DaemonErrorInfo, DaemonWorkerDescriptor};

fn resident(worker_id: &str) -> Arc<ResidentWorker> {
  let descriptor: DaemonWorkerDescriptor = serde_json::from_value(serde_json::json!({
      "version": 2,
      "workerId": worker_id,
      "pid": 0,
      "socketPath": "/tmp/none.sock",
      "recoveryJournalPath": "/tmp/none.jsonl",
      "supervisorSocketPath": "/tmp/none.sock",
      "authenticationToken": "test",
      "rootActiveSessionId": "none",
      "createdAt": "2026-09-26T00:00:00Z",
      "updatedAt": "2026-09-26T00:00:00Z",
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

/// Install a live command channel nobody drains (the returned halves
/// must outlive the routes under test, or the channel would read as a
/// dead connection): a wedged worker that accepts frames but never
/// answers.
async fn wedged_worker(
  resident: &Arc<ResidentWorker>,
) -> (
  tokio::sync::mpsc::Sender<WorkerRequest>,
  tokio::sync::mpsc::Receiver<WorkerRequest>,
) {
  let (cmd_tx, cmd_rx) = tokio::sync::mpsc::channel::<WorkerRequest>(WORKER_INFLIGHT_CAPACITY);
  *resident.cmd_tx.lock().await = Some(cmd_tx.clone());
  (cmd_tx, cmd_rx)
}

fn supervisor(dir: &std::path::Path) -> Supervisor {
  Supervisor::new(SupervisorOptions {
    socket_path: dir.join("daemon.sock"),
    agent_dir: dir.join("agent"),
  })
  .expect("supervisor")
}

/// The regression at the heart of the finding: a request-shaped client
/// command that finds its worker at the in-flight bound is answered
/// with the explicit typed refusal — never queued, never dropped,
/// never a silent timeout — while supervisor-internal traffic waits
/// inside its budget and surfaces the budget error instead.
#[tokio::test]
async fn a_saturated_worker_answers_client_requests_with_the_typed_overload_refusal() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = supervisor(dir.path());
  let resident = resident("w-busy");
  let (_cmd_tx, _cmd_rx) = wedged_worker(&resident).await;

  // Saturate: every in-flight slot held by a route awaiting a reply
  // that never comes.
  let inflight = Arc::clone(&resident.inflight);
  let mut held = Vec::new();
  for _ in 0..WORKER_INFLIGHT_CAPACITY {
    held.push(inflight.clone().acquire_owned().await.expect("permit"));
  }

  // The client command answers the overload refusal — an answer, not
  // an error and not a dropped request.
  let refused = supervisor
    .route_command_typed(
      &resident,
      "get_state",
      serde_json::json!({}),
      5_000,
      RouteAdmission::ClientRequest,
    )
    .await
    .expect("saturation answers, never errors");
  assert!(!refused.success);
  assert_eq!(
    refused.error.as_deref(),
    Some("Session worker w-busy is overloaded; retry later")
  );
  assert_eq!(refused.error_info, Some(DaemonErrorInfo::WorkerOverloaded));
  // The wire shape: the typed tag rides `errorInfo` (the Codex
  // `-32001` analog on our wire).
  let line = crate::protocol::response_line(&refused);
  assert_eq!(
    line["errorInfo"]["code"],
    serde_json::json!("worker_overloaded")
  );
  // Nothing was queued or held: the refusal was the whole exchange.
  assert!(
    resident.pending.lock().await.is_empty(),
    "the refused request never entered the in-flight set"
  );

  // Internal traffic at the same bound never refuses: it waits out
  // its budget and surfaces the budget error.
  let waited = supervisor
    .route_command_typed(
      &resident,
      "shutdown",
      serde_json::json!({}),
      25,
      RouteAdmission::SupervisorInternal,
    )
    .await;
  assert_eq!(
    waited.unwrap_err().to_string(),
    "Session worker timed out",
    "a saturated route waits out its budget, it never refuses"
  );
  assert!(resident.pending.lock().await.is_empty());

  // One freed slot admits the next client command again (it queues
  // and waits for its reply — bounded, visible, retryable).
  held.pop();
  let admitted = supervisor
    .route_command_typed(
      &resident,
      "get_state",
      serde_json::json!({}),
      25,
      RouteAdmission::ClientRequest,
    )
    .await;
  assert_eq!(
    admitted.unwrap_err().to_string(),
    "Session worker timed out",
    "a freed slot admits the request; only the wedged worker's silence fails it"
  );
}

/// The saturated internal route does not hold anything while it waits:
/// a slot freed mid-budget admits it (control-plane traffic recovers
/// with the worker instead of refusing).
#[tokio::test]
async fn a_saturated_internal_route_admits_once_a_slot_frees() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = supervisor(dir.path());
  let resident = resident("w-busy");
  let (_cmd_tx, _cmd_rx) = wedged_worker(&resident).await;
  let inflight = Arc::clone(&resident.inflight);
  let mut held = Vec::new();
  for _ in 0..WORKER_INFLIGHT_CAPACITY {
    held.push(inflight.clone().acquire_owned().await.expect("permit"));
  }
  let waiting = {
    let supervisor = std::sync::Arc::new(supervisor);
    let resident = Arc::clone(&resident);
    tokio::spawn(async move {
      supervisor
        .route_command_typed(
          &resident,
          "get_state",
          serde_json::json!({}),
          5_000,
          RouteAdmission::SupervisorInternal,
        )
        .await
    })
  };
  // Still waiting on admission, nothing queued.
  tokio::time::sleep(std::time::Duration::from_millis(50)).await;
  assert!(
    resident.pending.lock().await.is_empty(),
    "the waiting route has not been admitted yet"
  );
  // Freeing a slot admits the waiting route into the in-flight set.
  held.pop();
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
  loop {
    if resident.pending.lock().await.len() == 1 {
      break;
    }
    assert!(
      std::time::Instant::now() < deadline,
      "the freed slot never admitted the internal route"
    );
    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
  }
  waiting.abort();
}

/// The other saturation seam: a wedged writer whose parked frames
/// outlived their routes' budgets leaves free in-flight slots behind a
/// full queue — the client request must still answer the same explicit
/// refusal (never a silent queue-park), and internal traffic still
/// only ever waits.
#[tokio::test]
async fn a_full_queue_answers_client_requests_with_the_same_refusal() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = supervisor(dir.path());
  let resident = resident("w-wedged");
  let (cmd_tx, _cmd_rx) = wedged_worker(&resident).await;
  // Fill the queue while every in-flight slot stays free.
  for _ in 0..WORKER_INFLIGHT_CAPACITY {
    let _ = cmd_tx.try_send(WorkerRequest {
      request_id: uuid::Uuid::new_v4().to_string(),
      command_type: "get_state".to_string(),
      payload: serde_json::json!({}),
    });
  }
  let refused = supervisor
    .route_command_typed(
      &resident,
      "get_state",
      serde_json::json!({}),
      5_000,
      RouteAdmission::ClientRequest,
    )
    .await
    .expect("the full queue answers, never parks");
  assert!(!refused.success);
  assert_eq!(
    refused.error.as_deref(),
    Some("Session worker w-wedged is overloaded; retry later")
  );
  assert_eq!(
    refused.error_info,
    Some(eukhe_types::daemon::DaemonErrorInfo::WorkerOverloaded)
  );
  assert!(
    resident.pending.lock().await.is_empty(),
    "the refused request never entered the in-flight set"
  );
  let waited = supervisor
    .route_command_typed(
      &resident,
      "shutdown",
      serde_json::json!({}),
      25,
      RouteAdmission::SupervisorInternal,
    )
    .await;
  assert_eq!(
    waited.unwrap_err().to_string(),
    "Session worker timed out",
    "a full queue never refuses internal traffic"
  );
}

/// The retire-then-release straddle of the idle passivation fence
/// (a client route whose readiness check preceded the retire): a
/// retired worker refuses the client route after admission, before
/// anything is enqueued behind the stop.
#[tokio::test]
async fn a_retired_worker_admits_no_client_request() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = supervisor(dir.path());
  let resident = resident("w-retired");
  let (_cmd_tx, mut cmd_rx) = wedged_worker(&resident).await;
  resident.note_retired();
  let error = supervisor
    .route_command_typed(
      &resident,
      "cron_add",
      serde_json::json!({}),
      50,
      RouteAdmission::ClientRequest,
    )
    .await
    .expect_err("a retired worker refuses the client route");
  assert_eq!(error.to_string(), crate::supervisor::WORKER_NOT_CONNECTED);
  assert!(
    cmd_rx.try_recv().is_err(),
    "nothing was enqueued behind the retire"
  );
}

/// A worker that answers every request at once except the watches,
/// which it parks (a session that never goes idle). Every frame it
/// received is recorded.
async fn parking_worker(
  resident: &Arc<ResidentWorker>,
) -> Arc<std::sync::Mutex<Vec<WorkerRequest>>> {
  let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::channel::<WorkerRequest>(WORKER_INFLIGHT_CAPACITY);
  *resident.cmd_tx.lock().await = Some(cmd_tx);
  let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
  let responder = Arc::clone(resident);
  let record = Arc::clone(&seen);
  tokio::spawn(async move {
    while let Some(request) = cmd_rx.recv().await {
      let parks = matches!(
        request.command_type.as_str(),
        "wait_for_idle" | "cancel_request"
      );
      if !parks {
        if let Some(reply) = responder.pending.lock().await.remove(&request.request_id) {
          let _ = reply.send(crate::supervisor::registry::WorkerReply::Typed(
            crate::protocol::response_success(None, &request.command_type, None),
          ));
        }
      }
      record
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(request);
    }
  });
  seen
}

/// Poll an observable condition until it holds (bounded).
async fn until(mut condition: impl FnMut() -> bool) {
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
  while !condition() {
    assert!(std::time::Instant::now() < deadline, "condition never held");
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
  }
}

/// Cause 4 of the stuck-session audit: turn-long watches held one of
/// the 128 in-flight permits each, so accumulated waits starved the
/// worker and every later client request answered `worker_overloaded`.
/// Watches past the bound now take no permit, and status and kill
/// (control plane) and ordinary requests still go through.
#[tokio::test]
async fn watches_past_the_inflight_bound_never_block_status_or_kill() {
  use eukhe_types::daemon::DaemonCommand;
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = Arc::new(supervisor(dir.path()));
  let resident = resident("w-watched");
  let _seen = parking_worker(&resident).await;
  let selector = || "w-watched".to_string();
  let watch = DaemonCommand::WaitForIdle {
    id: None,
    active_session_id: selector(),
    wait_for_rlm_quiescence: None,
    rest: serde_json::Map::default(),
  };
  let watches = 2 * WORKER_INFLIGHT_CAPACITY;
  let parked: Vec<_> = (0..watches)
    .map(|_| {
      let supervisor = Arc::clone(&supervisor);
      let resident = Arc::clone(&resident);
      let (_, admission) = crate::supervisor::client_route(&watch);
      tokio::spawn(async move {
        supervisor
          .route_command_typed(
            &resident,
            "wait_for_idle",
            serde_json::json!({}),
            60_000,
            admission,
          )
          .await
      })
    })
    .collect();
  // Readiness: every watch is parked on the worker.
  until(|| {
    resident
      .pending
      .try_lock()
      .is_ok_and(|pending| pending.len() == watches)
  })
  .await;
  assert_eq!(
    resident.inflight.available_permits(),
    WORKER_INFLIGHT_CAPACITY,
    "a watch holds no in-flight permit"
  );
  for command in [
    DaemonCommand::GetState {
      id: None,
      active_session_id: selector(),
      rest: serde_json::Map::default(),
    },
    DaemonCommand::Kill {
      id: None,
      active_session_id: selector(),
      rest: serde_json::Map::default(),
    },
    DaemonCommand::GetMessages {
      id: None,
      active_session_id: selector(),
      rest: serde_json::Map::default(),
    },
  ] {
    let command_type = command.wire_name();
    let response = supervisor
      .route_command_typed(
        &resident,
        command_type,
        serde_json::json!({}),
        1_000,
        crate::supervisor::client_route(&command).1,
      )
      .await
      .unwrap_or_else(|error| panic!("{command_type} must route: {error:#}"));
    assert!(response.success, "{command_type}: {response:?}");
  }
  for watch in parked {
    watch.abort();
  }
}

/// A watch whose requester's connection closed is cancelled: the route
/// answers nobody, its reply slot leaves the pending map, and the
/// worker is told to drop the parked wait (ADR 0011: the cancellation
/// reaches the resource, not only the awaiting future).
#[tokio::test]
async fn a_watch_whose_requester_left_is_cancelled_on_the_worker() {
  use eukhe_types::daemon::{DaemonCommand, DaemonWorkerCommand};
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = Arc::new(supervisor(dir.path()));
  let resident = resident("w-left");
  let seen = parking_worker(&resident).await;
  supervisor.registry.insert(Arc::clone(&resident)).await;
  resident.note_connection_live();
  resident.note_session_ready();
  let (queue, receiver) = tokio::sync::mpsc::channel(4);
  let attached =
    crate::supervisor::subscribers::ClientSubscriptions::new("gone".to_string(), queue);
  let route = {
    let supervisor = Arc::clone(&supervisor);
    tokio::spawn(async move {
      let command = DaemonCommand::WaitForIdle {
        id: None,
        active_session_id: "w-left".to_string(),
        wait_for_rlm_quiescence: None,
        rest: serde_json::Map::default(),
      };
      supervisor
        .route_client_command(&command, "client", &attached, "c-1", "wait_for_idle", None)
        .await
    })
  };
  until(|| {
    resident
      .pending
      .try_lock()
      .is_ok_and(|pending| pending.len() == 1)
  })
  .await;
  let watch_id = seen
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner)[0]
    .request_id
    .clone();
  // The requester's connection closes.
  drop(receiver);
  let (lines, stop) = route.await.expect("the route task lives");
  assert!(lines.is_empty() && !stop, "nobody is left to answer");
  assert!(resident.pending.lock().await.is_empty());
  until(|| {
    seen
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .iter()
      .any(|frame| {
        frame.command_type == "cancel_request"
          && matches!(
              serde_json::from_value(frame.payload.clone()),
              Ok(DaemonWorkerCommand::CancelRequest { request_id, .. })
                  if request_id == watch_id
          )
      })
  })
  .await;
}
