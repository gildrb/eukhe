use super::*;
use crate::orchestration::cron::store::input;
use crate::orchestration::cron::JobStatus;

#[test]
fn rlm_heartbeat_management() {
  let dir = tempfile::TempDir::new().unwrap();
  let store = AgentCronJobStore::new(dir.path().join("jobs.json"));
  let now = 1_700_000_000_000;
  let mut rlm_input = input("watch pods", "every 10m", now);
  rlm_input.source = Some(JobSource::RlmHeartbeat);
  let rlm = store.create_rlm_heartbeat(&rlm_input).unwrap();
  assert_eq!(store.list_rlm_heartbeats("live-1", false).len(), 1);
  let rejected = RlmHeartbeatUpdate {
    label: Some("not applied".to_owned()),
    schedule_text: Some("every 1m".to_owned()),
    prompt: Some("  ".to_owned()),
    now: Some(now + 1),
    ..Default::default()
  };
  assert!(store
    .update_rlm_heartbeat("live-1", &rlm.id, &rejected)
    .is_err());
  assert_eq!(
    store.list_rlm_heartbeats("live-1", false),
    std::slice::from_ref(&rlm)
  );
  // Pause via update.
  let paused = store
    .update_rlm_heartbeat(
      "live-1",
      &rlm.id,
      &RlmHeartbeatUpdate {
        status: Some(RlmHeartbeatStatusUpdate::Pause),
        now: Some(now + 1),
        ..Default::default()
      },
    )
    .unwrap()
    .unwrap();
  assert_eq!(paused.status, JobStatus::Paused);
  // Resume recomputes the next run.
  let resumed = store
    .update_rlm_heartbeat(
      "live-1",
      &rlm.id,
      &RlmHeartbeatUpdate {
        status: Some(RlmHeartbeatStatusUpdate::Resume),
        now: Some(now + 2),
        ..Default::default()
      },
    )
    .unwrap()
    .unwrap();
  assert_eq!(resumed.status, JobStatus::Active);
  // Delete cancels.
  let deleted = store
    .delete_rlm_heartbeat("live-1", &rlm.id, now + 3)
    .unwrap()
    .unwrap();
  assert_eq!(deleted.status, JobStatus::Cancelled);
  // Session teardown cancels all.
  let second = store.create_rlm_heartbeat(&rlm_input).unwrap();
  let cancelled = store
    .cancel_rlm_heartbeats_for_session("live-1", now + 4)
    .unwrap();
  assert_eq!(cancelled.len(), 1);
  assert_eq!(second.status, JobStatus::Active);
  assert_eq!(cancelled[0].status, JobStatus::Cancelled);
}
