//! RLM heartbeat operations: the agent-owned heartbeat jobs created and
//! managed through the rlm-heartbeat kernel skill (list/create/update/delete
//! plus session-teardown cancellation). Every status a job takes, and
//! whether it takes an edit at all, comes from the compiled core
//! (`eukhe_bend::rules::cron` `make`, `edit`, `halt`, `resume`).
//! Section of the port of the `AgentCronJobStore` half of core/cron-jobs.ts.

use crate::cron::JobSource;

use eukhe_bend::rules::cron::{self as rule, Again, Edit, Halt};

use super::facts::{fact_of, next_text};
use super::state::normalize_optional_label;
use super::{
    iso_from_millis, now_millis, AgentCronJobStore, CreateAgentCronJobInput,
    RlmHeartbeatStatusUpdate, RlmHeartbeatUpdate,
};
use crate::cron::{parse_agent_cron_schedule, AgentCronJob, ScheduleKind};

impl AgentCronJob {
    fn is_rlm_heartbeat(&self, active_session_id: &str) -> bool {
        self.active_session_id == active_session_id && self.source == JobSource::RlmHeartbeat
    }
}

impl AgentCronJobStore {
    pub fn list_rlm_heartbeats(
        &self,
        active_session_id: &str,
        include_inactive: bool,
    ) -> Vec<AgentCronJob> {
        let mut jobs: Vec<AgentCronJob> = self
            .read_jobs()
            .into_iter()
            .filter(|job| {
                job.is_rlm_heartbeat(active_session_id) && (include_inactive || job.is_live())
            })
            .collect();
        jobs.sort_by(AgentCronJob::compare_next_run);
        jobs
    }

    /// Create an RLM heartbeat job for a session.
    ///
    /// # Errors
    ///
    /// Returns an error when the schedule text cannot be parsed, when the
    /// schedule is not recurring, or when the heartbeat instruction is
    /// empty.
    pub fn create_rlm_heartbeat(
        &self,
        input: &CreateAgentCronJobInput,
    ) -> anyhow::Result<AgentCronJob> {
        self.insert_job(input.heartbeat(JobSource::RlmHeartbeat, "RLM heartbeat")?)
    }

    /// Apply label, prompt, schedule, status, or delivery-mode updates to an
    /// RLM heartbeat job. Returns `Ok(None)` when no matching job exists.
    ///
    /// # Errors
    ///
    /// Returns an error when a matching job exists but the update was
    /// rejected because the new instruction is empty or the new schedule is
    /// invalid or not recurring.
    pub fn update_rlm_heartbeat(
        &self,
        active_session_id: &str,
        id: &str,
        update: &RlmHeartbeatUpdate,
    ) -> anyhow::Result<Option<AgentCronJob>> {
        let now = update.now.unwrap_or_else(now_millis);
        let now_iso = iso_from_millis(now);
        self.mutate_jobs(|jobs| {
            let Some(job) = jobs
                .iter_mut()
                .find(|job| job.id == id && job.is_rlm_heartbeat(active_session_id))
            else {
                return Ok(None);
            };
            if edit_rlm_heartbeat(job, update, now, &now_iso).is_none() {
                anyhow::bail!(
                    "RLM heartbeat update rejected (empty instruction or non-recurring schedule)"
                );
            }
            Ok(Some(job.clone()))
        })
    }

    /// # Errors
    ///
    /// Returns an error when the state lock or write fails.
    pub fn delete_rlm_heartbeat(
        &self,
        active_session_id: &str,
        id: &str,
        now: u64,
    ) -> anyhow::Result<Option<AgentCronJob>> {
        let now_iso = iso_from_millis(now);
        self.mutate_jobs(|jobs| {
            Ok(jobs
                .iter_mut()
                .find(|job| job.id == id && job.is_rlm_heartbeat(active_session_id))
                .and_then(|job| job.halt(Halt::Delete, &now_iso))
                .cloned())
        })
    }

    /// # Errors
    ///
    /// Returns an error when the state lock or write fails.
    pub fn cancel_rlm_heartbeats_for_session(
        &self,
        active_session_id: &str,
        now: u64,
    ) -> anyhow::Result<Vec<AgentCronJob>> {
        self.stop_matching(&iso_from_millis(now), |job| {
            job.is_rlm_heartbeat(active_session_id)
        })
    }
}

/// Validate before changing the stored job. Only a recurring schedule and
/// a nonempty instruction can reach the pause or resume step.
fn edit_rlm_heartbeat(
    job: &mut AgentCronJob,
    update: &RlmHeartbeatUpdate,
    now: u64,
    now_iso: &str,
) -> Option<()> {
    let schedule = update
        .schedule_text
        .as_deref()
        .map(|text| parse_agent_cron_schedule(text, now))
        .transpose()
        .ok()?;
    if schedule
        .as_ref()
        .is_some_and(|(schedule, _)| schedule.kind == ScheduleKind::Once)
    {
        return None;
    }
    let fact = fact_of(job);
    let Edit::Edited {
        status,
        next: next_run,
    } = rule::edit(&fact, schedule.as_ref().map(|parsed| parsed.1))
    else {
        return None;
    };
    let prompt = update.prompt.as_deref().map(str::trim);
    if prompt == Some("") {
        return None;
    }

    if let Some(label) = &update.label {
        job.label = normalize_optional_label(Some(label));
    }
    job.delivery_mode = update.delivery_mode.or(job.delivery_mode);
    if let Some(prompt) = prompt {
        prompt.clone_into(&mut job.prompt);
    }
    if let Some(parsed) = schedule {
        job.schedule = parsed.0;
    }
    job.status = status;
    // The record keeps its next run as written unless the core answers
    // another one than it read.
    if next_run != fact.next {
        job.next_run_at = next_run.map(iso_from_millis);
    }
    match update.status {
        Some(RlmHeartbeatStatusUpdate::Pause) => {
            job.apply_cut(rule::halt(&fact_of(job), Halt::Pause));
        }
        Some(RlmHeartbeatStatusUpdate::Resume) => {
            if let Again::Resumed(becomes) = rule::resume(&fact_of(job), now) {
                job.next_run_at = next_text(job, becomes.next, now).ok().flatten();
                job.status = becomes.status;
                job.failure_streak = becomes.streak;
            }
        }
        None => {}
    }
    now_iso.clone_into(&mut job.updated_at);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cron::store::input;
    use crate::cron::JobStatus;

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
}
