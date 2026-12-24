use std::time::Instant;

use crate::chat::format_working_elapsed;
use crate::glyphs::{DASH, SEP};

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
          "{tasks} background {} running",
          if *tasks == 1 { "task" } else { "tasks" }
        ),
        busy: true,
      }),
      Self::Idle => None,
    }
  }
}

#[must_use]
pub fn park_label(park: &QuotaPark, now_ms: u64) -> String {
  let until = crate::heartbeats_picker::format_timestamp(&park.resume_at);
  let countdown = crate::heartbeats_picker::next_run_label(Some(&park.resume_at), now_ms);
  let limit = match &park.provider {
    Some(provider) => format!("{provider} usage limit"),
    None => "provider usage limit".to_string(),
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
  match waiting
    .longest_running_job()
    .and_then(|job| job_detail(job, now_ms))
  {
    Some(detail) => waiting.label_with_job_detail(SEP, &detail),
    None => waiting.label(SEP),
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
  Some(format!(
    "{count} {} running{}",
    if count == 1 { "job" } else { "jobs" },
    job_suffix(longest, now_ms)
  ))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::time::Duration;

  #[test]
  fn every_phase_maps_to_its_indicator() {
    let started = Instant::now();
    let now = started + Duration::from_secs(65);
    let phases = [
      TurnPhase::Sending,
      TurnPhase::Queued,
      TurnPhase::Reconnecting,
      TurnPhase::Requesting,
      TurnPhase::Thinking,
      TurnPhase::Writing,
      TurnPhase::WritingCode,
      TurnPhase::RunningTool,
      TurnPhase::Compacting,
      TurnPhase::Retrying,
    ];
    for phase in phases {
      let label = match phase {
        TurnPhase::Sending => "Sending",
        TurnPhase::Queued => "Queued",
        TurnPhase::Reconnecting => "Reconnecting",
        TurnPhase::Requesting => "Waiting",
        TurnPhase::Thinking => "Thinking",
        TurnPhase::Writing => "Writing",
        TurnPhase::WritingCode => "Writing code",
        TurnPhase::RunningTool => "Executing",
        TurnPhase::Compacting => "Compacting",
        TurnPhase::Retrying => "Retrying",
      };
      assert_eq!(
        AgentActivity::Working {
          phase,
          since: started
        }
        .indicator(now, 0),
        Some(Indicator {
          text: format!("{label} - 1m 05s"),
          busy: true,
        }),
        "{phase:?}"
      );
    }
  }

  #[test]
  fn between_turns_the_indicator_names_parks_and_background_work() {
    let now = Instant::now();
    let resume_ms = 1_792_764_300_000;
    let now_ms = resume_ms - 2 * 24 * 3_600_000;
    let parked = AgentActivity::Parked(QuotaPark {
      resume_at: "2026-10-23T14:05:00.000Z".to_string(),
      provider: Some("anthropic".to_string()),
    });
    let cases = [
            (
                parked,
                Some(Indicator {
                    text: "Parked until 2026-10-23 14:05 UTC (in 2d): anthropic usage limit -- resumes automatically; /model switches models now".to_string(),
                    busy: false,
                }),
            ),
            (
                AgentActivity::Waiting(WaitingOn {
                    jobs: vec![job("j1", "sleep 45", Some(now_ms - 723_000))],
                    subagents: 2,
                    ..WaitingOn::default()
                }),
                Some(Indicator {
                    text: "waiting on job j1 (sleep 45, 12m 03s) - 2 subagents".to_string(),
                    busy: true,
                }),
            ),
            (
                AgentActivity::Waiting(WaitingOn {
                    jobs: vec![job("j1", "sleep 45", None)],
                    ..WaitingOn::default()
                }),
                Some(Indicator {
                    text: "waiting on job j1 (sleep 45)".to_string(),
                    busy: true,
                }),
            ),
            (
                AgentActivity::Background { tasks: 1 },
                Some(Indicator {
                    text: "1 background task running".to_string(),
                    busy: true,
                }),
            ),
            (
                AgentActivity::Background { tasks: 3 },
                Some(Indicator {
                    text: "3 background tasks running".to_string(),
                    busy: true,
                }),
            ),
            (AgentActivity::Idle, None),
        ];
    for (activity, expected) in cases {
      match &activity {
        AgentActivity::Working { .. } => unreachable!("covered by the phase table"),
        AgentActivity::Parked(_)
        | AgentActivity::Waiting(_)
        | AgentActivity::Background { .. }
        | AgentActivity::Idle => {}
      }
      assert_eq!(activity.indicator(now, now_ms), expected, "{activity:?}");
    }
  }

  fn job(id: &str, label: &str, started_at_ms: Option<u64>) -> WaitingJob {
    WaitingJob {
      id: eukhe_types::job::JobId::new(id).expect("a job id"),
      kind: eukhe_types::daemon::WaitingJobKind::Cell,
      label: label.to_string(),
      started_at_ms,
    }
  }

  #[test]
  fn a_running_turn_names_its_jobs() {
    let now_ms = 10_000_000;
    assert_eq!(
      waited_job_label(&job("cell-7", "train model", Some(now_ms - 42_000)), now_ms),
      "Waiting on job cell-7 (train model, 42s)"
    );
    assert_eq!(
      waited_job_label(&job("cell-7", "", None), now_ms),
      "Waiting on job cell-7"
    );
    let cases = [
      (vec![], None),
      (
        vec![job("cell-1", "train model", Some(now_ms - 723_000))],
        Some("1 job running (train model, 12m 03s)"),
      ),
      (
        vec![
          job("cell-1", "fetch", Some(now_ms - 5_000)),
          job("shell-2", "cargo test", Some(now_ms - 65_000)),
        ],
        Some("2 jobs running (cargo test, 1m 05s)"),
      ),
    ];
    for (jobs, expected) in cases {
      let waiting = WaitingOn {
        jobs,
        ..WaitingOn::default()
      };
      assert_eq!(
        running_jobs_label(&waiting, now_ms).as_deref(),
        expected,
        "{waiting:?}"
      );
    }
  }
}
