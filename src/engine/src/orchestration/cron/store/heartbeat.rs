use crate::orchestration::cron::JobSource;

use eukhe_bend::rules::cron::{self as rule, Again, Halt};

use super::facts::{fact_of, next_text};
use super::state::heartbeat_of;
use super::{
  iso_from_millis, AgentCronJobStore, CreateAgentCronJobInput, HeartbeatManagementAction,
};
use crate::orchestration::cron::{is_heartbeat_cron_job, AgentCronJob};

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
#[path = "heartbeat_tests.rs"]
mod tests;
