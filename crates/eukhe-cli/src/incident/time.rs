use super::IncidentUsageError;
use eukhe_types::incident::{time_bound_ms, utc_parts};

/// Milliseconds since the Unix epoch (the TS `Date` time value).
pub(crate) type EpochMs = i64;

/// Parse a `--since`/`--until` bound. Times without a timezone are read
/// as UTC, matching the timestamps the daemon logs; "20:02" means today
/// at 20:02 UTC (TS `parseIncidentTimeBound`).
///
/// # Errors
///
/// Returns [`IncidentUsageError`] for a value that is not an ISO
/// date-time, a date, or a bare `HH:MM` today, or for an impossible date
/// or an invalid timezone offset.
pub(crate) fn parse_incident_time_bound(
  value: &str,
  now_ms: EpochMs,
  flag: &str,
) -> Result<EpochMs, IncidentUsageError> {
  let raw = value.trim();
  if raw.is_empty() {
    return Err(IncidentUsageError(format!("{flag} requires a time.")));
  }
  let invalid = || {
    IncidentUsageError(format!(
            "Invalid time for {flag}: \"{value}\". Use \"2026-09-16T20:02\", \"2026-09-16\", or \"20:02\" (today, UTC)."
        ))
  };
  time_bound_ms(raw, now_ms).ok_or_else(invalid)
}

/// `MM-DD HH:MM:SS` of the instant, UTC (TS `formatIncidentTime`).
pub(crate) fn format_incident_time(ms: EpochMs) -> String {
  let (_, month, day, hour, minute, second) = utc_parts(ms);
  format!("{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
}

#[cfg(test)]
#[path = "time_tests.rs"]
mod tests;
