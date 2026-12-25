pub mod rlm_heartbeat;
pub mod scheduler;
pub mod store;

use std::collections::BTreeSet;

use eukhe_types::heartbeat_command::{split_amount_unit, unit_multiplier};
use serde::{Deserialize, Serialize};

pub const DEFAULT_HEARTBEAT_DELIVERY_MODE: DeliveryMode = DeliveryMode::Steer;
const ONE_SECOND_MS: u64 = 1000;
const ONE_MINUTE_MS: u64 = 60 * ONE_SECOND_MS;

pub use eukhe_types::cron::JobStatus;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleKind {
  Once,
  Cron,
  Interval,
}

/// Who created a scheduled job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobSource {
  /// A plain scheduled prompt.
  Cron,
  /// A `/heartbeat` job.
  Heartbeat,
  /// A kernel `rlm_heartbeat` job.
  RlmHeartbeat,
  /// The wake of a session the provider quota parked.
  QuotaResume,
}

/// The source of a job record that names none: the plain scheduled prompt
/// a job created without a source is.
fn cron_source() -> JobSource {
  JobSource::Cron
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryMode {
  Steer,
  FollowUp,
}

/// A parsed schedule expression.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCronSchedule {
  pub kind: ScheduleKind,
  pub expression: String,
  /// Only for `interval` schedules.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub interval_ms: Option<u64>,
}

/// One scheduled job (persisted wire shape). Session identity fields are
/// required (the TS guard rejects records without them).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCronJob {
  pub id: String,
  pub status: JobStatus,
  #[serde(default = "cron_source")]
  pub source: JobSource,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub runtime_kind: Option<String>,
  /// Delivery mode for heartbeat jobs when the session is busy.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub delivery_mode: Option<DeliveryMode>,
  pub active_session_id: String,
  pub session_id: String,
  pub session_file: String,
  pub cwd: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
  pub prompt: String,
  pub schedule: AgentCronSchedule,
  #[serde(rename = "createdAt")]
  pub created_at: String,
  #[serde(rename = "updatedAt")]
  pub updated_at: String,
  #[serde(rename = "nextRunAt", default, skip_serializing_if = "Option::is_none")]
  pub next_run_at: Option<String>,
  #[serde(rename = "lastRunAt", default, skip_serializing_if = "Option::is_none")]
  pub last_run_at: Option<String>,
  #[serde(
    rename = "lastSkippedAt",
    default,
    skip_serializing_if = "Option::is_none"
  )]
  pub last_skipped_at: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_error: Option<String>,
  #[serde(rename = "runCount", default)]
  pub run_count: u64,
  /// Failed runs in a row since the last good run or resume. At 8 (the
  /// compiled core's cap, `bend/cron.bend` `CAP`) the job pauses until a
  /// user resumes it.
  #[serde(default, skip_serializing_if = "is_zero")]
  pub failure_streak: u32,
}

// serde's `skip_serializing_if` passes the field by reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(count: &u32) -> bool {
  *count == 0
}

/// Session activity snapshot used by heartbeat deferral.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
// The mirrored TS API shape is deliberate (the booleans are the
// product's own surface, not a refactor target).
#[allow(clippy::struct_excessive_bools)]
pub struct HeartbeatSessionActivity {
  pub is_streaming: bool,
  pub is_compacting: bool,
  pub is_retrying: bool,
  pub is_bash_running: bool,
  pub has_pending_session_work: bool,
  pub unfinished_action_count: usize,
}

/// Parse a schedule expression into a schedule plus its first run time.
/// `now_millis` is the epoch time in milliseconds.
///
/// # Errors
///
/// Returns an error when the trimmed expression is empty, when an
/// `in`/`every`/`each` delay cannot be parsed, when an `at <ISO date>` one-shot
/// is invalid or not in the future, or when the expression is not a valid cron
/// schedule with a next run time within one year.
pub fn parse_agent_cron_schedule(
  input: &str,
  now_millis: u64,
) -> anyhow::Result<(AgentCronSchedule, u64)> {
  let text = strip_matching_quotes(input.trim());
  if text.is_empty() {
    anyhow::bail!("Cron schedule cannot be empty");
  }
  // `in <n> <unit>`: one-shot. Unrecognized delays fall through to cron.
  let lower = text.to_lowercase();
  if let Some(delay) = lower
    .strip_prefix("in ")
    .and_then(|rest| delay_millis(rest, DelayKind::Once))
  {
    return Ok((
      AgentCronSchedule {
        kind: ScheduleKind::Once,
        expression: text.to_owned(),
        interval_ms: None,
      },
      now_millis + delay,
    ));
  }
  // `every|each <n> <unit>`: recurring interval.
  if let Some(interval_ms) = lower
    .strip_prefix("every ")
    .or_else(|| lower.strip_prefix("each "))
    .and_then(|rest| delay_millis(rest, DelayKind::Recurring))
  {
    if interval_ms < 10 * ONE_SECOND_MS {
      anyhow::bail!("Recurring interval must be at least 10 seconds");
    }
    return Ok((
      AgentCronSchedule {
        kind: ScheduleKind::Interval,
        expression: text.to_owned(),
        interval_ms: Some(interval_ms),
      },
      now_millis + interval_ms,
    ));
  }
  // `at <ISO date>`: one-shot.
  if lower.starts_with("at ") {
    let Some(when) = parse_iso_millis(text[3..].trim()) else {
      return Err(::core::convert::Into::into(anyhow::anyhow!(
        "Invalid one-shot schedule. Use: at <ISO date>"
      )));
    };
    if when <= now_millis {
      anyhow::bail!("One-shot schedule must be in the future");
    }
    return Ok((
      AgentCronSchedule {
        kind: ScheduleKind::Once,
        expression: text.to_owned(),
        interval_ms: None,
      },
      when,
    ));
  }
  let expression = normalize_cron_alias(text);
  let next_run_at = next_cron_run_after(&expression, now_millis)?;
  Ok((
    AgentCronSchedule {
      kind: ScheduleKind::Cron,
      expression,
      interval_ms: None,
    },
    next_run_at,
  ))
}

#[derive(Clone, Copy)]
enum DelayKind {
  Once,
  Recurring,
}

fn delay_millis(rest: &str, kind: DelayKind) -> Option<u64> {
  let (amount, unit) = split_amount_unit(rest)?;
  let allow_seconds = matches!(kind, DelayKind::Recurring);
  Some(amount.saturating_mul(unit_multiplier(unit, allow_seconds)?))
}

/// Normalize an optional heartbeat delivery mode string.
///
/// # Errors
///
/// Returns an error when `value` is `Some` but is neither `"steer"` nor
/// `"follow_up"`.
pub fn normalize_heartbeat_delivery_mode(
  value: Option<&str>,
) -> anyhow::Result<Option<DeliveryMode>> {
  value
    .map(|mode| {
      delivery_mode(mode).ok_or_else(|| {
        anyhow::anyhow!("Heartbeat delivery mode must be \"steer\" or \"follow_up\"")
      })
    })
    .transpose()
}

fn delivery_mode(value: &str) -> Option<DeliveryMode> {
  [
    ("steer", DeliveryMode::Steer),
    ("follow_up", DeliveryMode::FollowUp),
  ]
  .into_iter()
  .find_map(|(name, mode)| (name == value).then_some(mode))
}

#[must_use]
pub fn is_heartbeat_cron_job(job: &AgentCronJob) -> bool {
  matches!(job.source, JobSource::Heartbeat | JobSource::RlmHeartbeat)
}

/// Whether a due heartbeat should wait instead of firing now: while the
/// session compacts, retries, runs a user bash command, holds suspended
/// work, or has unfinished actions outside a run. A streaming turn takes a
/// heartbeat in either delivery mode: a steer joins the turn, a follow-up
/// queues behind it and is delivered when the turn ends (a prompt sent
/// while streaming queues as the steer or follow-up its delivery mode
/// names).
#[must_use]
pub fn should_defer_heartbeat_cron_job(
  job: &AgentCronJob,
  activity: &HeartbeatSessionActivity,
) -> bool {
  is_heartbeat_cron_job(job)
    && (activity.is_compacting
      || activity.is_retrying
      || activity.is_bash_running
      || activity.has_pending_session_work
      || (!activity.is_streaming && activity.unfinished_action_count > 0))
}

/// Next run time for a schedule after `after_millis`.
///
/// # Errors
///
/// Returns an error when an interval schedule has no interval or a zero
/// interval, or when a cron expression is invalid or does not match within
/// one year.
pub fn next_run_at_for_schedule(
  schedule: &AgentCronSchedule,
  after_millis: u64,
) -> anyhow::Result<Option<u64>> {
  match schedule.kind {
    ScheduleKind::Once => Ok(None),
    ScheduleKind::Interval => {
      let Some(interval_ms) = schedule.interval_ms.filter(|ms| *ms > 0) else {
        anyhow::bail!("Invalid interval schedule: {}", schedule.expression);
      };
      Ok(Some(after_millis + interval_ms))
    }
    ScheduleKind::Cron => next_cron_run_after(&schedule.expression, after_millis).map(Some),
  }
}

/// One-line job summary (the TS format; timestamps in local rendering are
/// approximated by UTC ISO strings).
#[must_use]
pub fn format_agent_cron_job(job: &AgentCronJob) -> String {
  let next = job.next_run_at.as_deref().unwrap_or("-");
  let last = job.last_run_at.as_deref().unwrap_or("-");
  let preview: String = job.prompt.split_whitespace().collect::<Vec<_>>().join(" ");
  let preview: String = preview.chars().take(80).collect();
  let error = job
    .last_error
    .as_ref()
    .map_or_default(|error| format!(" error={error}"));
  let failures = if job.failure_streak > 0 {
    format!(" failures={}", job.failure_streak)
  } else {
    String::new()
  };
  let label = job
    .label
    .as_ref()
    .map_or_default(|label| format!(" label=\"{label}\""));
  let skipped = job
    .last_skipped_at
    .as_ref()
    .map_or_default(|skipped| format!(" skipped={skipped}"));
  let status = match job.status {
    JobStatus::Active => "active",
    JobStatus::Paused => "paused",
    JobStatus::Completed => "completed",
    JobStatus::Cancelled => "cancelled",
  };
  format!(
        "{} {status}{} next={next} last={last}{skipped} runs={}{failures} schedule=\"{}\" prompt=\"{preview}\"{error}",
        job.id, label, job.run_count, job.schedule.expression
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct CronFields {
  minute: BTreeSet<u32>,
  hour: BTreeSet<u32>,
  day_of_month: BTreeSet<u32>,
  month: BTreeSet<u32>,
  day_of_week: BTreeSet<u32>,
}

fn next_cron_run_after(expression: &str, after_millis: u64) -> anyhow::Result<u64> {
  let fields = parse_cron_expression(expression)?;
  // Start at the next whole minute.
  let candidate = (after_millis / ONE_MINUTE_MS + 1) * ONE_MINUTE_MS;
  let deadline = candidate + 366 * 24 * 60 * ONE_MINUTE_MS;
  (candidate..=deadline)
    .step_by(ONE_MINUTE_MS as usize)
    .find(|minute| matches_cron_fields(*minute, &fields))
    .ok_or_else(|| anyhow::anyhow!("Cron schedule did not match within one year: {expression}"))
}

fn parse_cron_expression(expression: &str) -> anyhow::Result<CronFields> {
  let parts: Vec<&str> = expression.split_whitespace().collect();
  if parts.len() != 5 {
    anyhow::bail!(
            "Unsupported cron schedule. Use 'in 10m', 'at <ISO date>', @hourly, or five fields: minute hour day month weekday"
        );
  }
  Ok(CronFields {
    minute: parse_cron_field(parts[0], 0, 59)?,
    hour: parse_cron_field(parts[1], 0, 23)?,
    day_of_month: parse_cron_field(parts[2], 1, 31)?,
    month: parse_cron_field(parts[3], 1, 12)?,
    day_of_week: parse_cron_field(parts[4], 0, 7)?,
  })
}

fn parse_cron_field(field: &str, min: u32, max: u32) -> anyhow::Result<BTreeSet<u32>> {
  let mut values = BTreeSet::new();
  for part in field.split(',') {
    if part.is_empty() {
      anyhow::bail!("Invalid cron field: {field}");
    }
    let (range_text, step) = if let Some((range, step)) = part.split_once('/') {
      (range, parse_cron_number(step, 1, max)?)
    } else {
      (part, 1)
    };
    let (start, end) = if range_text == "*" {
      (min, max)
    } else {
      // A value without a dash is a range with both ends equal;
      // `start > end` cannot fire there.
      let (start_text, end_text) = range_text
        .split_once('-')
        .unwrap_or((range_text, range_text));
      let start = parse_cron_number(start_text, min, max)?;
      let end = parse_cron_number(end_text, min, max)?;
      if start > end {
        anyhow::bail!("Invalid cron range: {range_text}");
      }
      (start, end)
    };
    values.extend((start..=end).step_by(step as usize));
  }
  Ok(values)
}

fn parse_cron_number(value: &str, min: u32, max: u32) -> anyhow::Result<u32> {
  if !value.chars().all(|char| char.is_ascii_digit()) {
    anyhow::bail!("Invalid cron number: {value}");
  }
  let parsed: u32 = value
    .parse()
    .map_err(|_| anyhow::anyhow!("Invalid cron number: {value}"))?;
  if !(min..=max).contains(&parsed) {
    anyhow::bail!("Cron number out of range: {value}");
  }
  Ok(parsed)
}

/// UTC civil-time matching for the five-field cron expression.
fn matches_cron_fields(timestamp_ms: u64, fields: &CronFields) -> bool {
  let (minute, hour, day, month, weekday) = civil_time(timestamp_ms);
  let day_matches =
    fields.day_of_week.contains(&weekday) || (weekday == 0 && fields.day_of_week.contains(&7));
  fields.minute.contains(&minute)
    && fields.hour.contains(&hour)
    && fields.day_of_month.contains(&day)
    && fields.month.contains(&month)
    && day_matches
}

/// (minute, hour, day-of-month, month, weekday) in UTC. Weekday: 0=Sunday.
fn civil_time(timestamp_ms: u64) -> (u32, u32, u32, u32, u32) {
  let days = timestamp_ms / (24 * 60 * ONE_MINUTE_MS);
  let seconds_of_day = (timestamp_ms % (24 * 60 * ONE_MINUTE_MS)) / ONE_SECOND_MS;
  let minute = (seconds_of_day / 60) % 60;
  let hour = seconds_of_day / 3600;
  // Civil date from days-since-epoch (Howard Hinnant's algorithm).
  let (_, month, day) = eukhe_types::calendar::civil_from_days(days as i64);
  let weekday = ((days + 4) % 7) as u32; // 1970-01-01 was a Thursday.
  (minute as u32, hour as u32, day, month, weekday)
}

fn normalize_cron_alias(text: &str) -> String {
  [
    ("@hourly", "0 * * * *"),
    ("@daily", "0 0 * * *"),
    ("@weekly", "0 0 * * 0"),
    ("@monthly", "0 0 1 * *"),
  ]
  .into_iter()
  .find_map(|(alias, expression)| (alias == text).then_some(expression.to_string()))
  .unwrap_or_else(|| text.to_string())
}

fn strip_matching_quotes(value: &str) -> &str {
  let bytes = value.as_bytes();
  let wrapped =
    bytes.len() >= 2 && bytes[0] == bytes[bytes.len() - 1] && matches!(bytes[0], b'"' | b'\'');
  if wrapped {
    &value[1..value.len() - 1]
  } else {
    value
  }
}

/// ISO-8601 parse to epoch millis (RFC 3339 subset).
pub(crate) fn parse_iso_millis(text: &str) -> Option<u64> {
  let text = text.trim();
  let (date, time) = text.split_once('T')?;
  let days = eukhe_types::calendar::parse_date_days(date)?;
  let (time, offset) = eukhe_types::calendar::split_offset_ms(time)?;
  let mut fields = time.splitn(3, ':');
  let hours: i32 = fields.next()?.parse().ok()?;
  let minutes: i32 = fields.next().unwrap_or("0").parse().ok()?;
  let seconds_part = fields.next().unwrap_or("0");
  let (seconds_part, fraction) = match seconds_part.split_once('.') {
    Some((seconds, fraction)) => {
      if !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
      }
      (
        seconds,
        i64::from(eukhe_types::calendar::fraction_ms(fraction)?),
      )
    }
    None => (seconds_part, 0),
  };
  let seconds: i32 = seconds_part.parse().ok()?;
  if hours > 23 || minutes > 59 || seconds > 59 {
    return None;
  }
  let clock_ms = i64::from(hours) * 3_600_000
    + i64::from(minutes) * 60_000
    + i64::from(seconds) * 1000
    + fraction;
  let millis = days
    .checked_mul(86_400_000)?
    .checked_add(clock_ms)?
    .checked_sub(offset.unwrap_or(0))?;
  u64::try_from(millis).ok()
}

/// Whether a job is due at `now_millis`: what a claim pass of the compiled
/// core (`eukhe_bend::rules::cron::take`) makes of it.
#[must_use]
pub fn is_due_job(job: &AgentCronJob, now_millis: u64) -> bool {
  eukhe_bend::rules::cron::take(&store::fact_of(job), false, now_millis, now_millis)
    != eukhe_bend::rules::cron::Took::Keep
}

#[cfg(test)]
#[path = "cron_tests.rs"]
mod tests;
