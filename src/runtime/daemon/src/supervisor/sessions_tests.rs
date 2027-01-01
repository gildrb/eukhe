use super::*;
use crate::protocol::response_success;
use crate::supervisor::registry::{WorkerReply, WorkerRequest};
use crate::supervisor::SupervisorOptions;
use crate::transport::backpressure::WORKER_INFLIGHT_CAPACITY;
use eukhe_types::daemon::DaemonWorkerDescriptor;

struct PassiveReadProbe {
  reads: std::sync::atomic::AtomicUsize,
  pause: std::sync::Mutex<
    Option<(
      tokio::sync::oneshot::Sender<()>,
      std::sync::mpsc::Receiver<()>,
    )>,
  >,
}

static PASSIVE_READ_PROBES: std::sync::LazyLock<
  std::sync::Mutex<std::collections::HashMap<PathBuf, Arc<PassiveReadProbe>>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

pub(super) fn before_passive_read(file: &Path) {
  let probe = file
    .parent()
    .and_then(|parent| PASSIVE_READ_PROBES.lock().unwrap().get(parent).cloned());
  if let Some(probe) = probe {
    probe
      .reads
      .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pause = probe.pause.lock().unwrap().take();
    if let Some((entered, released)) = pause {
      let _ = entered.send(());
      assert!(
        !matches!(
          released.recv_timeout(std::time::Duration::from_secs(1)),
          Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        ),
        "the executor failed to release the passive reader"
      );
    }
  }
}

fn saved_family_fixture() -> (tempfile::TempDir, Arc<Supervisor>, PathBuf, [PathBuf; 3]) {
  use crate::observation::supervisor_roster_seed::tests::{append_family_edge, write_display_file};
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = Arc::new(supervisor(dir.path()));
  let sessions = dir.path().join("sessions");
  let artifacts = dir.path().join("artifacts");
  std::fs::create_dir_all(&sessions).expect("sessions");
  std::fs::create_dir_all(&artifacts).expect("artifacts");
  let root = sessions.join("root.jsonl");
  let child = artifacts.join("child.jsonl");
  let grandchild = artifacts.join("grandchild.jsonl");
  for file in [&root, &child, &grandchild] {
    write_display_file(file, "/project");
  }
  for (id, parent, child) in [
    ("child", &root, &child),
    ("grandchild", &child, &grandchild),
  ] {
    append_family_edge(&supervisor.options.agent_dir, &sessions, id, parent, child);
  }
  (dir, supervisor, sessions, [root, child, grandchild])
}

#[tokio::test]
async fn saved_root_lookup_uses_persisted_ids_and_preserves_ambiguity() {
  let (_dir, supervisor, sessions, [root, _, _]) = saved_family_fixture();
  let dir = sessions.to_string_lossy();
  let lookup = |cwd| supervisor.handle_saved_roots(Some(&dir), cwd, Some("persisted-id"));
  let rows = lookup(None).await.unwrap();
  assert_eq!(rows.len(), 1);
  assert_eq!(rows[0]["path"], root.to_string_lossy().as_ref());
  assert!(rows[0].get("allMessagesText").is_none());
  crate::observation::supervisor_roster_seed::tests::write_display_file(
    &sessions.join("second.jsonl"),
    "/other",
  );
  assert_eq!(lookup(None).await.unwrap().len(), 2);
  assert_eq!(lookup(Some("/project")).await.unwrap().len(), 1);
}

fn resident(worker_id: &str, session_file: Option<&Path>) -> Arc<ResidentWorker> {
  let mut descriptor = json!({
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
  });
  if let Some(session_file) = session_file {
    descriptor["sessionFile"] = json!(session_file.to_string_lossy());
  }
  let descriptor: DaemonWorkerDescriptor = serde_json::from_value(descriptor).expect("descriptor");
  ResidentWorker::new(
    worker_id.to_string(),
    descriptor,
    PathBuf::from("/tmp/none.descriptor.json"),
  )
}

async fn wedged_worker(
  resident: &Arc<ResidentWorker>,
) -> tokio::sync::mpsc::Receiver<WorkerRequest> {
  let (cmd_tx, cmd_rx) = tokio::sync::mpsc::channel::<WorkerRequest>(WORKER_INFLIGHT_CAPACITY);
  *resident.cmd_tx.lock().await = Some(cmd_tx);
  cmd_rx
}

async fn responsive_worker(resident: &Arc<ResidentWorker>, state: Value) {
  let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::channel::<WorkerRequest>(WORKER_INFLIGHT_CAPACITY);
  *resident.cmd_tx.lock().await = Some(cmd_tx);
  let responder = Arc::clone(resident);
  tokio::spawn(async move {
    while let Some(request) = cmd_rx.recv().await {
      let reply = responder.pending.lock().await.remove(&request.request_id);
      if let Some(reply) = reply {
        let _ = reply.send(WorkerReply::Typed(response_success(
          Some(&request.request_id),
          &request.command_type,
          Some(state.clone()),
        )));
      }
    }
  });
}

fn supervisor(dir: &Path) -> Supervisor {
  Supervisor::new(SupervisorOptions {
    socket_path: dir.join("daemon.sock"),
    agent_dir: dir.join("agent"),
  })
  .expect("supervisor")
}

#[tokio::test(start_paused = true)]
async fn a_wedged_resident_does_not_hold_the_all_true_list_past_the_client_deadline() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = Arc::new(supervisor(dir.path()));
  let wedged = resident("w-wedged", Some(&dir.path().join("w-wedged.jsonl")));
  let _wedged_rx = wedged_worker(&wedged).await;
  supervisor.registry.insert(Arc::clone(&wedged)).await;
  let healthy = resident("w-healthy", Some(&dir.path().join("w-healthy.jsonl")));
  let state = json!({ "id": "w-healthy", "lifecycle": "live", "sessionName": "healthy-name" });
  responsive_worker(&healthy, state).await;
  supervisor.registry.insert(Arc::clone(&healthy)).await;

  let start = tokio::time::Instant::now();
  let rows = supervisor.handle_list(Some(true), None, None).await;
  let response = list_response("l1", "list", rows);
  let elapsed = start.elapsed();

  assert!(response.success);
  let rows = response
    .data
    .expect("sessions data")
    .get("sessions")
    .and_then(Value::as_array)
    .cloned()
    .expect("session rows");
  let wedged_row = rows
    .iter()
    .find(|row| row.get("id").and_then(Value::as_str) == Some("w-wedged"))
    .expect("wedged row");
  assert_eq!(
    wedged_row.get("lifecycle").and_then(Value::as_str),
    Some("recovering")
  );
  let healthy_row = rows
    .iter()
    .find(|row| row.get("id").and_then(Value::as_str) == Some("w-healthy"))
    .expect("healthy row");
  assert_eq!(
    healthy_row.get("sessionName").and_then(Value::as_str),
    Some("healthy-name")
  );
  assert!(
    elapsed < std::time::Duration::from_millis(ROUTE_TIMEOUT_MS),
    "one wedged resident held the list for {elapsed:?}"
  );
}

#[tokio::test(start_paused = true)]
async fn a_named_create_name_check_does_not_wait_out_the_client_deadline_behind_a_wedged_resident()
{
  let dir = tempfile::TempDir::new().expect("temp dir");
  let supervisor = Arc::new(supervisor(dir.path()));
  let wedged = resident("w-wedged", None);
  let _wedged_rx = wedged_worker(&wedged).await;
  supervisor.registry.insert(Arc::clone(&wedged)).await;

  let start = tokio::time::Instant::now();
  let verdict = supervisor
    .assert_session_name_available(&create_name_scope("fresh-name", None))
    .await;
  let elapsed = start.elapsed();

  assert!(verdict.is_ok(), "an unreachable resident is skipped");
  assert!(
    elapsed < std::time::Duration::from_millis(ROUTE_TIMEOUT_MS),
    "the name check waited {elapsed:?} behind one wedged resident"
  );
}

#[tokio::test(flavor = "current_thread")]
async fn saved_family_blocking_read_keeps_heartbeat_live_and_cancels_between_children() {
  let (_dir, supervisor, sessions, files) = saved_family_fixture();
  let (entered, waiting) = tokio::sync::oneshot::channel();
  let (release, released) = std::sync::mpsc::channel();
  let probe = Arc::new(PassiveReadProbe {
    reads: std::sync::atomic::AtomicUsize::new(0),
    pause: std::sync::Mutex::new(Some((entered, released))),
  });
  let artifacts = files[1].parent().unwrap().canonicalize().unwrap();
  PASSIVE_READ_PROBES
    .lock()
    .unwrap()
    .insert(artifacts.clone(), Arc::clone(&probe));
  let (stream, consumer) = mpsc::channel(16);
  let request = tokio::spawn(async move {
    supervisor
      .handle_saved_session_list(
        Some("/project"),
        Some(&sessions.to_string_lossy()),
        None,
        &json!("all"),
        "saved",
        &stream,
      )
      .await
  });
  tokio::time::timeout(std::time::Duration::from_secs(1), waiting)
    .await
    .expect("first passive read starts")
    .expect("read gate");
  tokio::time::timeout(std::time::Duration::from_secs(1), async {
    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
  })
  .await
  .expect("single-thread executor heartbeat");
  drop(consumer);
  release.send(()).expect("release passive read");
  let result = tokio::time::timeout(std::time::Duration::from_secs(1), request)
    .await
    .expect("cancelled scan finishes")
    .expect("request task");
  assert!(
    result.is_err(),
    "a cancelled scan must not publish partial authoritative rows"
  );
  assert_eq!(probe.reads.load(std::sync::atomic::Ordering::Relaxed), 1);
  PASSIVE_READ_PROBES.lock().unwrap().remove(&artifacts);
}

#[tokio::test]
async fn saved_family_stream_order_matches_final_rows_and_keeps_deleted_usage() {
  use crate::rlm_ledger::{RlmLedgerDeleteReason, RlmSpawnInput};
  use crate::session_usage::SessionUsageSummary;
  let (_dir, supervisor, sessions, files) = saved_family_fixture();
  let ledger = supervisor
    .rlm_spawn_ledger_for(Some(&sessions.to_string_lossy()))
    .await
    .unwrap();
  let deleted = files[1].with_file_name("deleted.jsonl");
  ledger
    .append_spawn(&RlmSpawnInput {
      child_id: "deleted".to_string(),
      parent: files[1].to_string_lossy().to_string(),
      child: deleted.to_string_lossy().to_string(),
      depth: 2,
      name: "deleted".to_string(),
    })
    .unwrap();
  ledger
    .append_delete_with_usage(
      "deleted",
      &deleted.to_string_lossy(),
      RlmLedgerDeleteReason::User,
      &SessionUsageSummary {
        input_tokens: 7,
        output_tokens: 3,
        cost: 0.25,
      },
    )
    .unwrap();
  let (stream, mut consumer) = mpsc::channel(16);
  let rows = supervisor
    .handle_saved_session_list(
      Some("/project"),
      Some(&sessions.to_string_lossy()),
      None,
      &json!("all"),
      "saved",
      &stream,
    )
    .await
    .expect("saved family");
  let mut streamed = Vec::new();
  while let Ok((frames, _)) = consumer.try_recv() {
    for frame in frames {
      if let Outbound::Line(value) = frame {
        if value["type"] == "session_list_item" {
          streamed.push(value["session"]["path"].clone());
        }
      }
    }
  }
  let paths: Vec<_> = rows.iter().map(|row| row["path"].clone()).collect();
  assert_eq!(
    streamed, paths,
    "stream and final response keep the same family order"
  );
  assert_eq!(
    paths,
    files
      .iter()
      .map(|file| json!(file.to_string_lossy()))
      .collect::<Vec<_>>()
  );
  assert_eq!(rows[1]["deletedDescendantUsage"]["inputTokens"], 7);
  assert_eq!(rows[1]["deletedDescendantUsage"]["cost"], 0.25);
  assert!(rows[2].get("deletedDescendantUsage").is_none());
}
