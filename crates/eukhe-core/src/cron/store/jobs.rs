use std::sync::Arc;

use crate::cron::JobSource;
use eukhe_types::platform::kill_point::kill_point;
use uuid::Uuid;

use super::state::{
  claim_due_in_state, heartbeat_of, normalize_optional_label, recover_interrupted_in_state,
  resolve_path,
};
use eukhe_bend::rules::cron::{self as rule, Cut, Finished, Halt, Pin};

use super::facts::{fact_of, next_text, next_text_at, stored_next};
use super::{
  iso_from_millis, now_millis, AgentCronJobStore, CancelJobsFilter, CreateAgentCronJobInput,
  DispatchOutcome, DispatchResultOptions, RunningDispatch, SessionBinding,
};
use crate::cron::{
  is_due_job, parse_agent_cron_schedule, parse_iso_millis, AgentCronJob, AgentCronSchedule,
  DeliveryMode, JobStatus, ScheduleKind, DEFAULT_HEARTBEAT_DELIVERY_MODE,
};

impl CreateAgentCronJobInput {
  pub(super) fn heartbeat(&self, source: JobSource, name: &str) -> anyhow::Result<AgentCronJob> {
    let now = self.now.unwrap_or_else(now_millis);
    let parsed = parse_agent_cron_schedule(&self.schedule_text, now)?;
    if parsed.0.kind == ScheduleKind::Once {
      anyhow::bail!("{name} schedule must be recurring");
    }
    let prompt = self.prompt.trim();
    if prompt.is_empty() {
      anyhow::bail!("{name} instruction cannot be empty");
    }
    let delivery = self
      .delivery_mode
      .unwrap_or(DEFAULT_HEARTBEAT_DELIVERY_MODE);
    Ok(self.make(now, parsed, prompt, source, Some(delivery)))
  }

  fn make(
    &self,
    now: u64,
    (schedule, first_run): (AgentCronSchedule, u64),
    prompt: &str,
    source: JobSource,
    delivery_mode: Option<DeliveryMode>,
  ) -> AgentCronJob {
    let now_iso = iso_from_millis(now);
    let made = rule::make(first_run);
    AgentCronJob {
      id: Uuid::new_v4().to_string(),
      status: made.status,
      source,
      runtime_kind: self.runtime_kind.clone(),
      delivery_mode,
      active_session_id: self.active_session_id.clone(),
      session_id: self.session_id.clone(),
      session_file: self.session_file.clone(),
      cwd: self.cwd.clone(),
      label: normalize_optional_label(self.label.as_deref()),
      prompt: prompt.to_string(),
      schedule,
      created_at: now_iso.clone(),
      updated_at: now_iso,
      next_run_at: Some(iso_from_millis(made.next)),
      last_run_at: None,
      last_skipped_at: None,
      last_error: None,
      run_count: 0,
      failure_streak: made.streak,
    }
  }
}

impl AgentCronJob {
  /// Missing runs sort last. Equal stored times need no parsing.
  pub(super) fn compare_next_run(&self, other: &Self) -> std::cmp::Ordering {
    let (Some(left), Some(right)) = (&self.next_run_at, &other.next_run_at) else {
      return other.next_run_at.cmp(&self.next_run_at);
    };
    if left == right {
      return std::cmp::Ordering::Equal;
    }
    parse_iso_millis(left)
      .unwrap_or(0)
      .cmp(&parse_iso_millis(right).unwrap_or(0))
  }

  pub(super) fn is_live(&self) -> bool {
    matches!(self.status, JobStatus::Active | JobStatus::Paused)
  }

  pub(super) fn is_session_heartbeat(&self, active_session_id: &str) -> bool {
    self.active_session_id == active_session_id && self.source == JobSource::Heartbeat
  }

  /// Only a cut changes the record; keep the stored text of an unchanged next run.
  pub(super) fn apply_cut(&mut self, cut: Cut) -> Option<&mut Self> {
    let Cut::Cut { status, next } = cut else {
      return None;
    };
    self.next_run_at = next_text_at(self, next);
    self.status = status;
    Some(self)
  }

  pub(super) fn halt(&mut self, how: Halt, now_iso: &str) -> Option<&Self> {
    self.apply_cut(rule::halt(&fact_of(self), how))?;
    now_iso.clone_into(&mut self.updated_at);
    Some(self)
  }
}

impl AgentCronJobStore {
  pub fn list(&self) -> Vec<AgentCronJob> {
    let mut jobs = self.read_jobs();
    jobs.sort_by(AgentCronJob::compare_next_run);
    jobs
  }

  /// Create a cron job from the input schedule and prompt.
  ///
  /// # Errors
  ///
  /// Returns an error when the prompt is empty or the schedule text cannot
  /// be parsed.
  pub fn create(&self, input: &CreateAgentCronJobInput) -> anyhow::Result<AgentCronJob> {
    let prompt = input.prompt.trim();
    if prompt.is_empty() {
      anyhow::bail!("Cron job prompt cannot be empty");
    }
    let now = input.now.unwrap_or_else(now_millis);
    let parsed = parse_agent_cron_schedule(&input.schedule_text, now)?;
    let source = input.source.unwrap_or(JobSource::Cron);
    self.insert_job(input.make(now, parsed, prompt, source, /*delivery_mode*/ None))
  }

  pub(super) fn insert_job(&self, job: AgentCronJob) -> anyhow::Result<AgentCronJob> {
    self.mutate_jobs(|jobs| {
      jobs.push(job.clone());
      Ok(())
    })?;
    Ok(job)
  }

  /// Bind jobs stored for a session file to a live session id on restore, or
  /// move a live session's jobs to a new file when it switches. A session
  /// keeps one `/heartbeat` job: when the move brings the live session a
  /// second active or paused one (a switch to a session file that kept its
  /// own heartbeat), the newest stays and the compiled core stops the
  /// others (`rule::halt` with [`Halt::Stop`]; laws/cron.bend
  /// `cron_heartbeat_unique`). Returns the jobs it changed, as written.
  ///
  /// # Errors
  ///
  /// Returns an error when the state lock or write fails.
  pub fn rebind_session_jobs(
    &self,
    input: &SessionBinding,
    now: u64,
  ) -> anyhow::Result<Vec<AgentCronJob>> {
    let target_session_file = resolve_path(&input.session_file);
    let now_iso = iso_from_millis(now);
    self.mutate_jobs(|jobs| {
      let mut changed = Vec::new();
      for (index, job) in jobs.iter_mut().enumerate() {
        if job.active_session_id != input.active_session_id
          && resolve_path(&job.session_file) != target_session_file
        {
          continue;
        }
        if job.active_session_id == input.active_session_id
          && job.session_id == input.session_id
          && resolve_path(&job.session_file) == target_session_file
          && job.cwd == input.cwd
        {
          continue;
        }
        changed.push(index);
        job.active_session_id.clone_from(&input.active_session_id);
        job.session_id.clone_from(&input.session_id);
        job.session_file.clone_from(&input.session_file);
        job.cwd.clone_from(&input.cwd);
      }
      // The heartbeat `get_heartbeat` reads: the newest.
      let newest = heartbeat_of(jobs, &input.active_session_id).map(|(index, _)| index);
      for (index, job) in jobs.iter_mut().enumerate() {
        if Some(index) != newest
          && job.is_session_heartbeat(&input.active_session_id)
          && job.halt(Halt::Stop, &now_iso).is_some()
        {
          changed.push(index);
        }
      }
      changed.sort_unstable();
      changed.dedup();
      Ok(
        changed
          .into_iter()
          .map(|index| jobs[index].clone())
          .collect(),
      )
    })
  }
  /// Stop the jobs of a session (the compiled core decides each:
  /// `rule::halt` with [`Halt::Stop`]: an active or paused job is
  /// cancelled, a completed or cancelled one stays).
  ///
  /// # Errors
  ///
  /// Returns an error when the state lock or write fails.
  pub fn cancel_jobs_for_session(
    &self,
    input: &CancelJobsFilter,
    now: u64,
  ) -> anyhow::Result<Vec<AgentCronJob>> {
    let now_iso = iso_from_millis(now);
    let target_session_file = input.session_file.as_ref().map(|file| resolve_path(file));
    self.stop_matching(&now_iso, |job| {
      input
        .active_session_id
        .as_ref()
        .is_some_and(|id| *id == job.active_session_id)
        || input
          .session_id
          .as_ref()
          .is_some_and(|id| *id == job.session_id)
        || target_session_file
          .as_ref()
          .is_some_and(|file| resolve_path(&job.session_file) == *file)
    })
  }

  pub(super) fn stop_matching(
    &self,
    now_iso: &str,
    matches: impl Fn(&AgentCronJob) -> bool,
  ) -> anyhow::Result<Vec<AgentCronJob>> {
    self.mutate_jobs(|jobs| {
      Ok(
        jobs
          .iter_mut()
          .filter(|job| matches(job))
          .filter_map(|job| job.halt(Halt::Stop, now_iso))
          .cloned()
          .collect(),
      )
    })
  }
  /// # Errors
  ///
  /// Returns an error when the state lock or write fails.
  pub fn cancel(&self, id: &str, now: u64) -> anyhow::Result<Option<AgentCronJob>> {
    let now_iso = iso_from_millis(now);
    self.mutate_jobs(|jobs| {
      let Some(job) = jobs
        .iter_mut()
        .find(|job| job.id == id)
        .and_then(|job| job.apply_cut(rule::cancel(&fact_of(job))))
      else {
        return Ok(None);
      };
      job.updated_at = now_iso;
      Ok(Some(job.clone()))
    })
  }

  pub fn due(&self, now: u64) -> Vec<AgentCronJob> {
    self
      .read_jobs()
      .into_iter()
      .filter(|job| is_due_job(job, now))
      .collect()
  }

  /// Atomically claim due jobs: advance their schedule and record
  /// dispatches owned by this process. Each claimed dispatch runs until
  /// its [`RunningDispatch`] drops. A claim on record is a fire's intent
  /// (kill point `fire:intended`).
  ///
  /// # Errors
  ///
  /// Returns an error when the state lock or write fails.
  pub fn claim_due(&self, due_at: u64, claimed_at: u64) -> anyhow::Result<Vec<RunningDispatch>> {
    let dispatches =
      self.mutate_states(|state| claim_due_in_state(state, due_at, claimed_at, &self.owner))?;
    if !dispatches.is_empty() {
      kill_point("fire", "intended");
    }
    Ok(
      dispatches
        .into_iter()
        .map(|dispatch| RunningDispatch::new(dispatch, Arc::clone(&self.owner)))
        .collect(),
    )
  }

  pub fn get_claimed_job(&self, id: &str) -> Option<AgentCronJob> {
    self
      .read_states()
      .into_iter()
      .find(|state| {
        state
          .dispatches
          .iter()
          .any(|dispatch| dispatch.job_id == id)
      })?
      .jobs
      .into_iter()
      .find(|job| job.id == id && job.status == JobStatus::Active)
  }

  /// The finish step of a claimed dispatch, as the compiled core decides
  /// it over the whole file (`rule::finish_all`): the claim record of the
  /// dispatch goes, and the first job it names records the result (only
  /// an active job counts one; a one-shot is completed; a failed run of
  /// a repeating job counts one more failure in a row, pushes the next
  /// run out by the backoff, never earlier than the schedule, or, at the
  /// cap, pauses the job; a good run sets the count back to 0; a skip
  /// leaves it). With no claim record of the dispatch (cleared by a
  /// recovery), nothing changes. Returns the updated job, or `None` when
  /// no job counted the result. A counted result on record ends the fire
  /// (kill point `fire:finished`).
  ///
  /// # Errors
  ///
  /// Returns an error when the state lock or write fails.
  pub fn record_dispatch_result(
    &self,
    dispatch_id: &str,
    result: &DispatchResultOptions,
  ) -> anyhow::Result<Option<AgentCronJob>> {
    let now = result.now.unwrap_or_else(now_millis);
    let now_iso = iso_from_millis(now);
    let mut updated = None;
    self.mutate_states(|state| {
      let closed = {
        let (slots, claims) = state.project(
          |key, dispatch| Pin::Pinned {
            key,
            hit: dispatch.id == dispatch_id,
          },
          state.unread_dispatches.iter().map(|_| Pin::Unpinned),
        );
        rule::finish_all(
          &slots,
          &claims,
          result.outcome == DispatchOutcome::Ran,
          result.error.is_some(),
          now,
        )
      };
      state.apply_keep(closed.keep, drop);
      for (job, finished) in state.jobs.iter_mut().zip(closed.jobs) {
        let becomes = match finished {
          Finished::Untouched => continue,
          Finished::Ran(becomes) => {
            job.last_run_at = Some(now_iso.clone());
            job.last_error.clone_from(&result.error);
            job.run_count += 1;
            becomes
          }
          Finished::Skipped(becomes) => {
            job.last_skipped_at = Some(now_iso.clone());
            becomes
          }
        };
        job.next_run_at = next_text(job, becomes.next, now).ok().flatten();
        job.status = becomes.status;
        job.failure_streak = becomes.streak;
        job.updated_at.clone_from(&now_iso);
        updated = Some(job.clone());
      }
      Vec::new()
    })?;
    if updated.is_some() {
      kill_point("fire", "finished");
    }
    Ok(updated)
  }

  /// Clear the claims this process may clear: its own claims with no live
  /// run (their pass unwound), and the claims of dead processes. The live
  /// claim of another process is never cleared. Returns the active jobs
  /// whose run was interrupted (a one-shot among them is due again at its
  /// cleared claim's occurrence, to fire under its original request id).
  ///
  /// # Errors
  ///
  /// Returns an error when the state lock or write fails.
  pub fn recover_interrupted_dispatches(&self, now: u64) -> anyhow::Result<Vec<AgentCronJob>> {
    let mut recovered = Vec::new();
    self.mutate_states(|state| {
      recover_interrupted_in_state(state, now, &mut recovered, &self.owner);
      Vec::new()
    })?;
    Ok(recovered)
  }

  pub fn next_active_run_at(&self) -> Option<u64> {
    self
      .read_jobs()
      .iter()
      .filter(|job| job.status == JobStatus::Active)
      .filter_map(stored_next)
      .min()
  }
}

#[cfg(test)]
#[path = "jobs_tests.rs"]
mod tests;
