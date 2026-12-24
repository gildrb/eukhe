use crate::cron::JobSource;

use eukhe_bend::rules::cron::{self as rule, Again, Halt};

use super::facts::{fact_of, next_text};
use super::state::heartbeat_of;
use super::{
  iso_from_millis, AgentCronJobStore, CreateAgentCronJobInput, HeartbeatManagementAction,
};
use crate::cron::{is_heartbeat_cron_job, AgentCronJob};

impl AgentCronJobStore {
  pub fn get_heartbeat(&self, active_session_id: &str) -> Option<AgentCronJob> {
    heartbeat_of(&self.read_jobs(), active_session_id).map(|(_, job)| job.clone())
  }

  /// # Errors
  pub fn create_heartbeat(&self, input: &CreateAgentCronJobInput) -> anyhow::Result<AgentCronJob> {
    let job = input.heartbeat(JobSource::Heartbeat, "Heartbeat")?;
    self.mutate_jobs(|jobs| {
      for existing in jobs.iter_mut() {
        if existing.is_session_heartbeat(&input.active_session_id) {
          existing.halt(Halt::Stop, &job.created_at);
        }
      }
      jobs.push(job.clone());
      Ok(())
    })?;
    Ok(job)
  }

  /// # Errors
  pub fn pause_heartbeat(
    &self,
    active_session_id: &str,
    now: u64,
  ) -> anyhow::Result<Option<AgentCronJob>> {
    self.change_current_heartbeat(active_session_id, HeartbeatManagementAction::Pause, now)
  }

  /// # Errors
  pub fn resume_heartbeat(
    &self,
    active_session_id: &str,
    now: u64,
  ) -> anyhow::Result<Option<AgentCronJob>> {
    self.change_current_heartbeat(active_session_id, HeartbeatManagementAction::Resume, now)
  }

  /// # Errors
  pub fn clear_heartbeat(
    &self,
    active_session_id: &str,
    now: u64,
  ) -> anyhow::Result<Option<AgentCronJob>> {
    self.change_current_heartbeat(active_session_id, HeartbeatManagementAction::Stop, now)
  }

  fn change_current_heartbeat(
    &self,
    active_session_id: &str,
    action: HeartbeatManagementAction,
    now: u64,
  ) -> anyhow::Result<Option<AgentCronJob>> {
    self.change_heartbeat(action, now, |jobs| {
      let (_, heartbeat) = heartbeat_of(jobs, active_session_id)?;
      jobs.iter().position(|job| job.id == heartbeat.id)
    })
  }

  /// # Errors
  pub fn manage_heartbeat(
    &self,
    active_session_id: &str,
    id: &str,
    action: HeartbeatManagementAction,
    now: u64,
  ) -> anyhow::Result<Option<AgentCronJob>> {
    self.change_heartbeat(action, now, |jobs| {
      jobs.iter().position(|job| {
        job.id == id && job.active_session_id == active_session_id && is_heartbeat_cron_job(job)
      })
    })
  }

  fn change_heartbeat(
    &self,
    action: HeartbeatManagementAction,
    now: u64,
    select: impl FnOnce(&[AgentCronJob]) -> Option<usize>,
  ) -> anyhow::Result<Option<AgentCronJob>> {
    let now_iso = iso_from_millis(now);
    self.mutate_jobs(|jobs| {
      let Some(index) = select(jobs) else {
        return Ok(None);
      };
      let job = &mut jobs[index];
      let changed: Option<&AgentCronJob> = match action {
        HeartbeatManagementAction::Pause => job.halt(Halt::Pause, &now_iso),
        HeartbeatManagementAction::Stop => job.halt(Halt::Stop, &now_iso),
        HeartbeatManagementAction::Resume => {
          let becomes = match rule::resume(&fact_of(job), now) {
            Again::Resumed(becomes) => becomes,
            Again::Ended => return Ok(None),
            Again::NotRecurring => {
              anyhow::bail!("Heartbeat schedule must be recurring")
            }
          };
          job.next_run_at = next_text(job, becomes.next, now)?;
          job.status = becomes.status;
          job.failure_streak = becomes.streak;
          job.updated_at = now_iso;
          Some(job)
        }
      };
      Ok(changed.cloned())
    })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::cron::store::input;
  use crate::cron::JobStatus;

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
      crate::platform::lock_dir::LockDir::acquire(&path, std::time::Duration::from_secs(30))
        .unwrap();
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
    let paused = store.pause_heartbeat("live-1", now + 1).unwrap().unwrap();
    assert_eq!(paused.status, JobStatus::Paused);
    assert_eq!(paused.next_run_at, None);
    let resumed = store.resume_heartbeat("live-1", now + 2).unwrap().unwrap();
    assert_eq!(resumed.status, JobStatus::Active);
    assert!(resumed.next_run_at.is_some());
    let second = store
      .create_heartbeat(&input("new instruction", "every 2m", now + 3))
      .unwrap();
    assert_eq!(store.get_heartbeat("live-1").unwrap().id, second.id);
    assert_eq!(store.list().len(), 2);
    let jobs = store.list();
    let cancelled_first = jobs.iter().find(|job| job.id != second.id).unwrap();
    assert_eq!(cancelled_first.status, JobStatus::Cancelled);
    let cleared = store.clear_heartbeat("live-1", now + 4).unwrap().unwrap();
    assert_eq!(cleared.status, JobStatus::Cancelled);
    assert!(store
      .create_heartbeat(&input("nope", "in 10m", now))
      .is_err());
  }
}
