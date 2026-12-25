use super::*;
use std::time::Duration;

/// Every phase, each with the label its indicator shows. The match is
/// exhaustive: a new phase fails to compile here until it has a label
/// and a place in this table.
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

/// Between turns: a park names its wake time, its countdown, and its
/// provider and never reads as idle; the work a session waits on is
/// named in the agreed wording (ASCII separator); background work
/// counts; an idle agent shows nothing.
#[test]
fn between_turns_the_indicator_names_parks_and_background_work() {
  let now = Instant::now();
  // 2026-10-23T14:05:00Z, two days after `now_ms`.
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

/// The rows under a running turn's loader: the job its tool call
/// waits on, else the count of running jobs with the longest-running
/// one's label and elapsed time; nothing when no job runs.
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
