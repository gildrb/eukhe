use std::time::Instant;

use crate::chat::format_working_elapsed;
use crate::glyphs::{DASH, SEP};

/// The phase of one agent's turn, from the user's Enter until it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnPhase {
  /// The prompt left the composer; the daemon has not admitted it yet.
  Sending,
  /// The daemon admitted the prompt; its run has not started yet (the
  /// turn prepares, or waits behind another run).
  Queued,
  /// The link to the session's worker dropped mid-turn; the client is
  /// re-attaching.
  Reconnecting,
  /// The request is out and no token has arrived yet.
  Requesting,
  /// The model streams its reasoning.
  Thinking,
  /// The model streams its answer.
  Writing,
  /// The model streams a tool call's arguments.
  WritingCode,
  /// A tool call runs.
  RunningTool,
  /// The context is being compacted.
  Compacting,
  /// A provider failure waits for its retry, or the turn re-routes to a
  /// backup model.
  Retrying,
}

impl TurnPhase {
  /// The phase's label on the working indicator.
  #[must_use]
  pub fn label(self) -> &'static str {
    match self {
      Self::Sending => "Sending",
      Self::Queued => "Queued",
      Self::Reconnecting => "Reconnecting",
      Self::Requesting => "Waiting",
      Self::Thinking => "Thinking",
      Self::Writing => "Writing",
      Self::WritingCode => "Writing code",
      Self::RunningTool => "Executing",
      Self::Compacting => "Compacting",
      Self::Retrying => "Retrying",
    }
  }
}

/// A session parked until its provider's usage resets (the session
/// summary's `quotaPark`): no turn runs, and the session resumes on its
/// own at `resume_at`.
pub use eukhe_types::daemon::QuotaPark;

/// The work a session waits on between turns (the session summary's
/// `waitingOn`): each one's end wakes the session into another turn.
pub use eukhe_types::daemon::{WaitingJob, WaitingOn};

/// What one agent is doing at a glance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentActivity {
  /// A turn runs: its phase, and when it started (the user's Enter, or
  /// the run's start when another client or a wake started it).
  Working { phase: TurnPhase, since: Instant },
  /// No turn runs: the session waits for its provider's usage reset.
  Parked(QuotaPark),
  /// No turn runs, but the session waits on work whose end wakes it
  /// (its jobs, its subagents, its workflow runs): it is not done.
  Waiting(WaitingOn),
  /// No turn runs, but `tasks` background tasks do (subagents, workflow
  /// runs, shells, factory runs).
  Background { tasks: usize },
  /// Nothing runs.
  Idle,
}

/// What the indicator shows for one [`AgentActivity`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Indicator {
  /// The indicator text.
  pub text: String,
  /// Whether work runs (the indicator animates); a parked session waits.
  pub busy: bool,
}

impl AgentActivity {
  /// The indicator for this activity at `now` (`now_ms`: the wall clock
  /// in Unix milliseconds, for a park's countdown); `None` when idle.
  #[must_use]
  pub fn indicator(&self, now: Instant, now_ms: u64) -> Option<Indicator> {
    match self {
      Self::Working { phase, since } => Some(Indicator {
        text: format!(
          "{}{SEP}{}",
          phase.label(),
          format_working_elapsed(now.saturating_duration_since(*since).as_secs())
        ),
        busy: true,
      }),
      Self::Parked(park) => Some(Indicator {
        text: park_label(park, now_ms),
        busy: false,
      }),
      Self::Waiting(waiting) => Some(Indicator {
        text: waiting_label(waiting, now_ms),
        busy: true,
      }),
      Self::Background { tasks } => Some(Indicator {
        text: format!(
          "{tasks} background {} running",
          crate::memory_block::plural_word(*tasks as u64, "task", "tasks")
        ),
        busy: true,
      }),
      Self::Idle => None,
    }
  }
}

/// `Parked until <time> UTC (<countdown>): <provider> usage limit -- ...`.
#[must_use]
pub fn park_label(park: &QuotaPark, now_ms: u64) -> String {
  let until = crate::heartbeats_picker::format_timestamp(&park.resume_at);
  let countdown = crate::heartbeats_picker::next_run_label(Some(&park.resume_at), now_ms);
  let limit = if let Some(provider) = &park.provider {
    format!("{provider} usage limit")
  } else {
    "provider usage limit".to_string()
  };
  format!(
        "Parked until {until} UTC ({countdown}): {limit} {DASH} resumes automatically; /model switches models now"
    )
}

/// What a job runs and for how long: `<label>, <elapsed>` (each part only
/// when known); `None` when neither is.
#[must_use]
pub fn job_detail(job: &WaitingJob, now_ms: u64) -> Option<String> {
  let elapsed = job
    .started_at_ms
    .map(|start| format_working_elapsed(now_ms.saturating_sub(start) / 1_000));
  let parts: Vec<String> = [(!job.label.is_empty()).then(|| job.label.clone()), elapsed]
    .into_iter()
    .flatten()
    .collect();
  (!parts.is_empty()).then(|| parts.join(", "))
}

/// ` (<detail>)` of [`job_detail`], or nothing.
fn job_suffix(job: &WaitingJob, now_ms: u64) -> String {
  job_detail(job, now_ms).map_or_else(String::new, |detail| format!(" ({detail})"))
}

/// The between-turns wording of what a session waits on: the agreed
/// [`WaitingOn::label`], its job part naming the longest-running job's
/// label and elapsed time.
#[must_use]
pub fn waiting_label(waiting: &WaitingOn, now_ms: u64) -> String {
  if let Some(detail) = waiting
    .longest_running_job()
    .and_then(|job| job_detail(job, now_ms))
  {
    waiting.label_with_job_detail(SEP, &detail)
  } else {
    waiting.label(SEP)
  }
}

/// The row under a running turn's loader while its tool call waits on a
/// job: `Waiting on job <id> (<label>, <elapsed>)`.
#[must_use]
pub fn waited_job_label(job: &WaitingJob, now_ms: u64) -> String {
  format!("Waiting on job {}{}", job.id, job_suffix(job, now_ms))
}

/// The row under a running turn's loader while the session's jobs run:
/// `<n> jobs running (<label>, <elapsed>)` of the longest-running job;
/// `None` when none runs.
#[must_use]
pub fn running_jobs_label(waiting: &WaitingOn, now_ms: u64) -> Option<String> {
  let longest = waiting.longest_running_job()?;
  let count = waiting.jobs.len();
  let jobs = crate::memory_block::plural(count as u64, "job", "jobs");
  Some(format!("{jobs} running{}", job_suffix(longest, now_ms)))
}

#[cfg(test)]
#[path = "activity_tests.rs"]
mod tests;
