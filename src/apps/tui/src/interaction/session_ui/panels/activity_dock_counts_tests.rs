use super::paused_heartbeat_count;
use crate::panels::heartbeats_picker::{parse_heartbeat_job, HeartbeatEntry};
use serde_json::json;

fn entry(job_json: &serde_json::Value) -> HeartbeatEntry {
  HeartbeatEntry {
    job: parse_heartbeat_job(job_json).expect("job parses"),
    session_name: None,
    first_message: None,
  }
}

fn job(id: &str, status: &str) -> serde_json::Value {
  json!({
      "id": id,
      "status": status,
      "source": "heartbeat",
      "activeSessionId": "live-1",
      "sessionId": "sess-1",
      "schedule": {"kind": "interval", "expression": "every 30m"},
  })
}

/// The dock's paused count is the helper the dock reads (not a local
/// recount) and stays label-independent: unlabeled agent heartbeats
/// (the dogfood repro) count exactly like labeled ones.
#[test]
fn dock_counts_heartbeats_and_paused() {
  let labeled = entry(&job("labeled", "active"));
  let mut unlabeled = job("unlabeled", "active");
  unlabeled["label"] = serde_json::Value::Null;
  let unlabeled = entry(&unlabeled);
  let paused = entry(&job("b", "paused"));
  let catalog = vec![labeled, unlabeled, paused];
  assert_eq!(catalog.len(), 3);
  assert_eq!(paused_heartbeat_count(&catalog), 1);
  // An all-active catalog renders no paused suffix.
  let active = vec![entry(&job("a", "active")), entry(&job("c", "active"))];
  assert_eq!(paused_heartbeat_count(&active), 0);
}

/// Operator scoping: the session wrapper passes no child session ids,
/// so a nested session's heartbeat drops while the session's own
/// rows stay (TS `scopeHeartbeatsToSession` kept the children's jobs
/// -- the divergence lives in the caller).
#[test]
fn dock_heartbeats_scope_to_the_current_session_only() {
  let own = entry(&job("own", "active"));
  // The child's durable session differs: with an empty child-id
  // list it must drop even though its active id also differs.
  let mut child = job("child", "active");
  child["activeSessionId"] = json!("child-live");
  child["sessionId"] = json!("sess-child");
  let child = entry(&child);
  let scoped = crate::panels::heartbeats_picker::scope_heartbeats(
    vec![own, child],
    Some("live-1"),
    Some("sess-1"),
    &[],
  );
  assert_eq!(scoped.len(), 1);
  assert_eq!(scoped[0].job.id, "own");
}

/// Operator scoping: the dock's bash indicator counts only runs
/// actively running right now -- finished runs stay in the bash view
/// as rows, never in the indicator.
#[test]
fn dock_bash_counts_only_running_runs() {
  let activities = crate::panels::bash_view::parse_bash_activities(&json!({"activities": [
      {"id":"a","command":"sleep 1","status":"running"},
      {"id":"b","command":"echo hi","status":"finished","exitCode":0},
      {"id":"c","command":"sleep 2","status":"running"},
  ]}));
  let running = activities
    .iter()
    .filter(|activity| activity.running())
    .count();
  assert_eq!(running, 2, "finished runs never inflate the indicator");
  assert_eq!(activities.len(), 3);
}
