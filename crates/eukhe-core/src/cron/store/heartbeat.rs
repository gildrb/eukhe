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

  /// Create the heartbeat job for a session, cancelling its existing
  /// active/paused heartbeat first.
  ///
  /// # Errors
  ///
  /// Returns an error when the schedule text cannot be parsed, when the
  /// schedule is not recurring, or when the heartbeat instruction is empty.
  pub fn create_heartbeat(&self, input: &CreateAgentCronJobInput) -> anyhow::Result<AgentCronJob> {
    let job = input.heartbeat(JobSource::Heartbeat, "Heartbeat")?;
    self.mutate_jobs(|jobs| {
      // Stop the session's existing heartbeats (the compiled core
      // leaves a completed or cancelled one as it is).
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
  ///
  /// Returns an error when the state lock or write fails.
  pub fn pause_heartbeat(
    &self,
    active_session_id: &str,
    now: u64,
  ) -> anyhow::Result<Option<AgentCronJob>> {
    self.change_current_heartbeat(active_session_id, HeartbeatManagementAction::Pause, now)
  }

  /// Resume the heartbeat for a session, recomputing its next run time.
  /// Returns `Ok(None)` when the session has no heartbeat.
  ///
  /// # Errors
  ///
  /// Returns an error when the stored schedule is invalid or not
  /// recurring.
  pub fn resume_heartbeat(
    &self,
    active_session_id: &str,
    now: u64,
  ) -> anyhow::Result<Option<AgentCronJob>> {
    self.change_current_heartbeat(active_session_id, HeartbeatManagementAction::Resume, now)
  }

  /// # Errors
  ///
  /// Returns an error when the state lock or write fails.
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
      // The newest heartbeat names the job. As with cancel, the first
      // record with that id is the one the store changes.
      let (_, heartbeat) = heartbeat_of(jobs, active_session_id)?;
      jobs.iter().position(|job| job.id == heartbeat.id)
    })
  }

  /// Apply a pause, stop, or resume management action to a heartbeat job.
  /// Returns `Ok(None)` when no matching heartbeat job was found (cancelled
  /// and completed jobs are left untouched).
  ///
  /// # Errors
  ///
  /// Returns an error when resuming a job whose stored schedule is invalid
  /// or not recurring.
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
