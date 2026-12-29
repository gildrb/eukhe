use super::*;
use serde_json::json;
use std::sync::Arc;

async fn created_worker() -> Arc<Worker> {
  let dir = std::env::temp_dir().join(format!("pa-worker-pause-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  let config = crate::worker::WorkerConfig {
    socket_path: dir.join("worker.sock"),
    supervisor_socket_path: std::path::PathBuf::new(),
    token: "token".to_string(),
    worker_instance_id: String::new(),
    active_session_id: "pause-session".to_string(),
    agent_dir: dir.join("agent"),
    recovery_journal_path: dir.join("recovery.jsonl"),
    script: Some(json!({ "responses": ["ack"] })),
  };
  let worker = Arc::new(Worker::new(config, None));
  let created = worker
    .dispatch(
      "create",
      &json!({ "noSession": true, "cwd": "/tmp", "name": "pauses" }),
    )
    .await;
  assert!(created.success, "create failed: {created:?}");
  worker
}

/// Wire shape: acquire answers `{ pauseId }`, the same lease
/// deduplicates to the same id, a different lease mints a new one.
#[tokio::test]
async fn acquire_dedupes_on_the_lease_key() {
  let worker = created_worker().await;
  let first = worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({
          "activeSessionId": "pause-session",
          "leaseKey": "[\"conn-1\",\"owner\",\"lease-1\"]",
          "clientId": "conn-1",
      }),
    )
    .await;
  assert!(first.success, "{first:?}");
  let pause_id = first.data.unwrap()["pauseId"].clone();
  assert!(pause_id.as_str().is_some_and(|id| !id.is_empty()));

  let again = worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({
          "activeSessionId": "pause-session",
          "leaseKey": "[\"conn-1\",\"owner\",\"lease-1\"]",
          "clientId": "conn-1",
      }),
    )
    .await;
  assert_eq!(again.data.unwrap()["pauseId"], pause_id);

  let other = worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({
          "activeSessionId": "pause-session",
          "leaseKey": "[\"conn-1\",\"owner\",\"lease-2\"]",
          "clientId": "conn-1",
      }),
    )
    .await;
  assert_ne!(other.data.unwrap()["pauseId"], pause_id);
}

/// Wire shape: release answers the plain TS success for an unknown
/// id, the ownership error for a foreign client, and lifts the gate
/// for the owner.
#[tokio::test]
async fn release_answers_the_ts_outcome_ladder() {
  let worker = created_worker().await;
  let acquire = worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({ "activeSessionId": "pause-session", "leaseKey": "k", "clientId": "conn-1" }),
    )
    .await;
  let pause_id = acquire.data.unwrap()["pauseId"]
    .as_str()
    .unwrap()
    .to_string();
  assert!(worker.input_pauses.paused());

  // Unknown id: the plain TS success.
  let unknown = worker
    .dispatch(
      "release_session_input_pause",
      &json!({ "activeSessionId": "pause-session", "pauseId": "ghost", "clientId": "conn-1" }),
    )
    .await;
  assert!(unknown.success);
  assert_eq!(unknown.data, None);

  // Foreign owner: the TS ownership error.
  let foreign = worker
    .dispatch(
      "release_session_input_pause",
      &json!({ "activeSessionId": "pause-session", "pauseId": pause_id, "clientId": "conn-2" }),
    )
    .await;
  assert!(!foreign.success);
  assert_eq!(
    foreign.error.as_deref(),
    Some(format!("Session input pause is owned by another client: {pause_id}").as_str())
  );

  // Owner release lifts the gate.
  let released = worker
    .dispatch(
      "release_session_input_pause",
      &json!({ "activeSessionId": "pause-session", "pauseId": pause_id, "clientId": "conn-1" }),
    )
    .await;
  assert!(released.success);
  assert!(!worker.input_pauses.paused());
}

/// The admission gate: held pauses keep queued input queued, a release
/// admits it again.
#[tokio::test]
async fn the_gate_holds_queued_input_until_released() {
  let worker = created_worker().await;
  worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({ "activeSessionId": "pause-session", "leaseKey": "k", "clientId": "conn-1" }),
    )
    .await;
  assert!(worker.input_pauses.paused());
  worker.release_input_pauses_for_detach("conn-1");
  assert!(!worker.input_pauses.paused());
  // A foreign client's detach release does not lift the gate.
  worker
    .dispatch(
      "acquire_session_input_pause",
      &json!({ "activeSessionId": "pause-session", "leaseKey": "k", "clientId": "conn-1" }),
    )
    .await;
  worker.release_input_pauses_for_detach("conn-2");
  assert!(worker.input_pauses.paused());
}
