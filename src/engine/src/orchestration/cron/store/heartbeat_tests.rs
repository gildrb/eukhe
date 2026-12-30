use super::*;
use crate::orchestration::cron::store::input;
use crate::orchestration::cron::JobStatus;

#[test]
fn pause_does_not_ack_when_state_lock_is_held() {
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("jobs.json");
  let store = AgentCronJobStore::new(path.clone());
  let now = 1_700_000_000_000;
  let heartbeat = store
    .create_heartbeat(&input("continue", "every 5m", now))
    .unwrap();
  let before = std::fs::read(&path).unwrap();
  let held =
    eukhe_platform::lock_dir::LockDir::acquire(&path, std::time::Duration::from_secs(30)).unwrap();
  assert!(store.pause_heartbeat("live-1", now + 1).is_err());
  assert_eq!(std::fs::read(&path).unwrap(), before);
  drop(held);
  assert_eq!(store.get_heartbeat("live-1"), Some(heartbeat));
}

#[test]
fn heartbeat_lifecycle() {
  let dir = tempfile::TempDir::new().unwrap();
  let store = AgentCronJobStore::new(dir.path().join("jobs.json"));
  let now = 1_700_000_000_000;
  let heartbeat = store
    .create_heartbeat(&input("continue the mission", "every 5m", now))
    .unwrap();
  assert_eq!(store.get_heartbeat("live-1").unwrap().id, heartbeat.id);
  // Pause clears nextRunAt.
  let paused = store.pause_heartbeat("live-1", now + 1).unwrap().unwrap();
  assert_eq!(paused.status, JobStatus::Paused);
  assert_eq!(paused.next_run_at, None);
  // Resume recomputes nextRunAt.
  let resumed = store.resume_heartbeat("live-1", now + 2).unwrap().unwrap();
  assert_eq!(resumed.status, JobStatus::Active);
  assert!(resumed.next_run_at.is_some());
  // A second create cancels the first.
  let second = store
    .create_heartbeat(&input("new instruction", "every 2m", now + 3))
    .unwrap();
  assert_eq!(store.get_heartbeat("live-1").unwrap().id, second.id);
  assert_eq!(store.list().len(), 2);
  let jobs = store.list();
  let cancelled_first = jobs.iter().find(|job| job.id != second.id).unwrap();
  assert_eq!(cancelled_first.status, JobStatus::Cancelled);
  // Clear cancels.
  let cleared = store.clear_heartbeat("live-1", now + 4).unwrap().unwrap();
  assert_eq!(cleared.status, JobStatus::Cancelled);
  // One-shot schedules are rejected for heartbeats.
  assert!(store
    .create_heartbeat(&input("nope", "in 10m", now))
    .is_err());
}
