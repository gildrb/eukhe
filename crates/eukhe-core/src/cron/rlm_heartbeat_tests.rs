use super::*;

fn binding() -> SessionBinding {
  SessionBinding {
    session_id: "session-1".to_string(),
    session_file: "/w/session.jsonl".to_string(),
    cwd: "/w".to_string(),
  }
}

fn heartbeat_store() -> AgentCronJobStore {
  let dir = tempfile::TempDir::new().unwrap();
  AgentCronJobStore::new(dir.path().join("jobs.json"))
}

#[test]
fn rlm_heartbeat_host_requests() {
  let store = heartbeat_store();
  let bind = binding();
  // Create.
  let created = handle_rlm_heartbeat_host_request(
    "rlm_heartbeat.create",
    &json!({ "instruction": "watch pods", "interval": "every 10m", "label": "podwatch" }),
    &store,
    "live-1",
    &bind,
  )
  .unwrap();
  let heartbeat = created.response.get("heartbeat").cloned().unwrap();
  assert_eq!(heartbeat["status"], "active");
  assert_eq!(heartbeat["instruction"], "watch pods");
  assert_eq!(heartbeat["label"], "podwatch");
  assert_eq!(heartbeat["delivery_mode"], "steer");
  assert!(heartbeat["schedule"]["kind"].is_string());
  // Create carries the mutation (TS `createRlmHeartbeatForState`
  // wakes; it never withdraws a queued fire).
  let mutation = created.mutation.expect("create mutation");
  assert_eq!(mutation.job.id, heartbeat["id"].as_str().unwrap());
  assert_eq!(mutation.job.source, JobSource::RlmHeartbeat);
  assert_eq!(mutation.job.active_session_id, "live-1");
  assert!(!mutation.drop_queued);
  let id = heartbeat["id"].as_str().unwrap();
  // List.
  let listed = handle_rlm_heartbeat_host_request(
    "rlm_heartbeat.list",
    &json!({ "include_inactive": true }),
    &store,
    "live-1",
    &bind,
  )
  .unwrap();
  assert_eq!(listed.response["heartbeats"].as_array().unwrap().len(), 1);
  assert!(listed.mutation.is_none(), "a catalog read mutates nothing");
  // Update with pause.
  let paused = handle_rlm_heartbeat_host_request(
    "rlm_heartbeat.update",
    &json!({ "id": id, "status": "pause" }),
    &store,
    "live-1",
    &bind,
  )
  .unwrap();
  assert_eq!(paused.response["heartbeat"]["status"], "paused");
  // A pause withdraws the queued fire (TS `updateRlmHeartbeatForState`).
  let mutation = paused.mutation.expect("pause mutation");
  assert!(mutation.drop_queued);
  // Update requires a field.
  let error = handle_rlm_heartbeat_host_request(
    "rlm_heartbeat.update",
    &json!({ "id": id }),
    &store,
    "live-1",
    &bind,
  )
  .unwrap_err();
  assert!(error.to_string().contains("at least one field"));
  // Resume does not withdraw the queued fire (TS: resume-only keeps it).
  let resumed = handle_rlm_heartbeat_host_request(
    "rlm_heartbeat.update",
    &json!({ "id": id, "status": "resume" }),
    &store,
    "live-1",
    &bind,
  )
  .unwrap();
  assert_eq!(resumed.response["heartbeat"]["status"], "active");
  assert!(!resumed.mutation.expect("resume mutation").drop_queued);
  // Delete.
  let deleted = handle_rlm_heartbeat_host_request(
    "rlm_heartbeat.delete",
    &json!({ "id": id }),
    &store,
    "live-1",
    &bind,
  )
  .unwrap();
  assert_eq!(deleted.response["heartbeat"]["status"], "cancelled");
  assert!(deleted.mutation.expect("delete mutation").drop_queued);
  // Deleting again re-cancels (the TS delete does not check status).
  let again = handle_rlm_heartbeat_host_request(
    "rlm_heartbeat.delete",
    &json!({ "id": id }),
    &store,
    "live-1",
    &bind,
  )
  .unwrap();
  assert_eq!(again.response["heartbeat"]["status"], "cancelled");
  // Unknown type.
  let error =
    handle_rlm_heartbeat_host_request("rlm_heartbeat.nope", &json!({}), &store, "live-1", &bind)
      .unwrap_err();
  assert!(error
    .to_string()
    .contains("unknown RLM heartbeat request type"));
}
