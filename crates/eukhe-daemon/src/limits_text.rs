use std::time::{Duration, UNIX_EPOCH};

use eukhe_core::durable::budget::active_profile;
use eukhe_core::platform::{local_time, LocalTime};
use eukhe_types::budget::{grouped_count as count, AuthClass, LimitValue, RunKind, RunLimits};
use eukhe_types::quota::QuotaWindow;

pub const LIMITS_OFF: &str =
  "Limits off: runs go until finished; a limit set for a run still applies.";

pub type LocalClock<'a> = &'a dyn Fn(u64) -> Option<LocalTime>;

#[must_use]
pub fn local_clock(epoch_ms: u64) -> Option<LocalTime> {
  local_time(UNIX_EPOCH + Duration::from_millis(epoch_ms)).ok()
}

#[allow(
  clippy::cast_possible_wrap,
  reason = "epoch seconds stay far inside the i64 range"
)]
fn local_day(epoch_ms: u64, local: &LocalTime) -> i64 {
  ((epoch_ms / 1_000) as i64 + local.offset_seconds).div_euclid(86_400)
}

#[must_use]
pub fn local_when(at_ms: u64, now_ms: u64, clock: LocalClock<'_>) -> Option<String> {
  const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
  let (at, now) = (clock(at_ms)?, clock(now_ms)?);
  let time = format!("{:02}:{:02}", at.hour, at.minute);
  let day = local_day(at_ms, &at);
  Some(match day - local_day(now_ms, &now) {
    0 => time,
    1..=6 => {
      let weekday = usize::try_from((day + 4).rem_euclid(7)).unwrap_or_default();
      format!("{} {time}", WEEKDAYS[weekday])
    }
    _ => format!("{} {time}", at.date()),
  })
}

fn hours(ms: u64) -> String {
  match (ms % 3_600_000, ms % 60_000) {
    (0, _) => format!("{} h", ms / 3_600_000),
    (_, 0) => format!("{} min", ms / 60_000),
    (_, _) => format!("{} s", ms.div_ceil(1_000)),
  }
}

fn listed(items: &[String]) -> String {
  match items {
    [] => String::new(),
    [one] => one.clone(),
    [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
  }
}

fn work_limits(limits: &RunLimits) -> Vec<String> {
  let at = |value: Option<LimitValue>| value.and_then(LimitValue::at);
  let mut items = Vec::new();
  if let Some(ms) = at(limits.time_ms) {
    items.push(hours(ms));
  }
  if let Some(calls) = at(limits.tool_calls) {
    items.push(format!("{} tool calls", count(calls)));
  }
  if let Some(requests) = at(limits.requests) {
    items.push(format!("{} requests", count(requests)));
  }
  if let Some(micros) = at(limits.cost_micros) {
    let cents = micros.div_ceil(10_000);
    items.push(format!("${}.{:02}", cents / 100, cents % 100));
  }
  if let Some(tokens) = at(limits.tokens) {
    items.push(format!("{} tokens", count(tokens)));
  }
  items
}

#[must_use]
pub fn limits_on_line(plan_line: Option<u64>, profile: &dyn Fn(RunKind) -> RunLimits) -> String {
  let work = listed(&work_limits(&profile(RunKind::Interactive)));
  let at = match (plan_line, work.is_empty()) {
    (Some(percent), false) => {
      format!("{percent} % of each plan window, or at {work} per message")
    }
    (Some(percent), true) => format!("{percent} % of each plan window"),
    (None, false) => format!("{work} per message"),
    (None, true) => "the limits the profile sets".to_owned(),
  };
  let kinds: Vec<String> = [
    (RunKind::Loop, "loop"),
    (RunKind::Scheduled, "scheduled"),
    (RunKind::Autoresearch, "autoresearch"),
  ]
  .into_iter()
  .filter_map(|(kind, name)| {
    let ms = profile(kind).time_ms.and_then(LimitValue::at)?;
    Some(format!("{name} {}", hours(ms)))
  })
  .collect();
  let kinds = if kinds.is_empty() {
    String::new()
  } else {
    format!(" ({})", kinds.join(", "))
  };
  format!("Limits on: runs end with their answer at {at}{kinds}; /budget off turns them off.")
}

#[must_use]
pub fn on_line(auth: AuthClass, reserve: u64, profile: &serde_json::Value) -> String {
  let plan = match auth {
    AuthClass::Plan => Some(100 - reserve.min(100)),
    AuthClass::ApiKey | AuthClass::Local => None,
  };
  limits_on_line(plan, &|kind: RunKind| {
    active_profile(kind, auth, profile)
      .or_else(|_| active_profile(kind, auth, &serde_json::Value::Null))
      .unwrap_or_default()
  })
}

fn window_name(window: &QuotaWindow) -> String {
  let qualifier = window
    .label
    .split_once(' ')
    .map_or(String::new(), |(_, rest)| format!(" {rest}"));
  let length = match window.window_minutes {
    Some(minutes) if minutes > 0 && minutes % 1_440 == 0 => {
      format!("{}-day", minutes / 1_440)
    }
    Some(minutes) if minutes > 0 && minutes % 60 == 0 => format!("{}-hour", minutes / 60),
    Some(minutes) if minutes > 0 => format!("{minutes}-minute"),
    Some(_) | None => return format!("the {} window", window.label),
  };
  format!("the {length}{qualifier} window")
}

#[must_use]
pub fn plan_usage_line(
  window: &QuotaWindow,
  reserve_percent: u64,
  now_ms: u64,
  clock: LocalClock<'_>,
) -> String {
  let resets = window
    .resets_at_ms
    .and_then(|at| local_when(at, now_ms, clock))
    .map_or(String::new(), |when| format!(" (resets {when})"));
  format!(
    "Plan usage at {} % of {}{resets}; the run continues. /budget on ends runs at this point.",
    100 - reserve_percent.min(100),
    window_name(window)
  )
}

#[cfg(test)]
mod tests;
