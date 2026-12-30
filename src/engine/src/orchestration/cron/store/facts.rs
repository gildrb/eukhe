use eukhe_bend::rules::cron::{Fact, Next, Plan};

use super::iso_from_millis;
use crate::orchestration::cron::{
  next_run_at_for_schedule, parse_iso_millis, AgentCronJob, ScheduleKind,
};

pub(super) fn stored_next(job: &AgentCronJob) -> Option<u64> {
  job.next_run_at.as_deref().and_then(parse_iso_millis)
}

pub(crate) fn fact_of(job: &AgentCronJob) -> Fact {
  let plan = match (job.schedule.kind, job.schedule.interval_ms) {
    (ScheduleKind::Once, _) => Plan::Once,
    (ScheduleKind::Interval, Some(ms)) if ms > 0 => Plan::Every(ms),
    (ScheduleKind::Interval | ScheduleKind::Cron, _) => Plan::Rule,
  };
  Fact {
    status: job.status,
    plan,
    next: stored_next(job),
    streak: job.failure_streak,
  }
}

pub(crate) fn next_text_at(job: &AgentCronJob, next: Option<u64>) -> Option<String> {
  let ms = next?;
  if Some(ms) == stored_next(job) {
    job.next_run_at.clone()
  } else {
    Some(iso_from_millis(ms))
  }
}

/// # Errors
pub(crate) fn next_text(job: &AgentCronJob, next: Next, at: u64) -> anyhow::Result<Option<String>> {
  Ok(match next {
    Next::None => None,
    Next::At(ms) => next_text_at(job, Some(ms)),
    Next::Roll => next_run_at_for_schedule(&job.schedule, at)?.map(iso_from_millis),
  })
}
