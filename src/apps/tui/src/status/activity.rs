use std::time::Instant;

use crate::render::glyphs::{DASH, SEP};
use crate::transcript::chat::format_working_elapsed;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnPhase {
  Sending,
  Queued,
  Reconnecting,
  Requesting,
  Thinking,
  Writing,
  WritingCode,
  RunningTool,
  Compacting,
  Retrying,
}

impl TurnPhase {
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

pub use eukhe_types::daemon::QuotaPark;

pub use eukhe_types::daemon::{WaitingJob, WaitingOn};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentActivity {
  Working { phase: TurnPhase, since: Instant },
  Parked(QuotaPark),
  Waiting(WaitingOn),
  Background { tasks: usize },
  Idle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Indicator {
  pub text: String,
  pub busy: bool,
}

impl AgentActivity {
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
          "{} running",
          crate::transcript::memory_block::plural(
            *tasks as u64,
            "background task",
            "background tasks"
          )
        ),
        busy: true,
      }),
      Self::Idle => None,
    }
  }
}

#[must_use]
pub fn park_label(park: &QuotaPark, now_ms: u64) -> String {
  let until = crate::panels::heartbeats_picker::format_timestamp(&park.resume_at);
  let countdown = crate::panels::heartbeats_picker::next_run_label(Some(&park.resume_at), now_ms);
  let limit = if let Some(provider) = &park.provider {
    format!("{provider} usage limit")
  } else {
    "provider usage limit".to_string()
  };
  format!(
        "Parked until {until} UTC ({countdown}): {limit} {DASH} resumes automatically; /model switches models now"
    )
}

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

fn job_suffix(job: &WaitingJob, now_ms: u64) -> String {
  job_detail(job, now_ms).map_or_else(String::new, |detail| format!(" ({detail})"))
}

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

#[must_use]
pub fn waited_job_label(job: &WaitingJob, now_ms: u64) -> String {
  format!("Waiting on job {}{}", job.id, job_suffix(job, now_ms))
}

#[must_use]
pub fn running_jobs_label(waiting: &WaitingOn, now_ms: u64) -> Option<String> {
  let longest = waiting.longest_running_job()?;
  let count = waiting.jobs.len();
  let jobs = crate::transcript::memory_block::plural(count as u64, "job", "jobs");
  Some(format!("{jobs} running{}", job_suffix(longest, now_ms)))
}
