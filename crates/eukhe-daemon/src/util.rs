use std::time::{SystemTime, UNIX_EPOCH};

/// 12-char hex display id (port of `formatSessionDisplayId`): the last 12
/// hex characters of a random UUID.
#[must_use]
pub fn new_display_id() -> String {
  let mut simple = uuid::Uuid::new_v4().simple().to_string();
  simple.split_off(simple.len() - 12)
}

/// Milliseconds since the Unix epoch.
#[must_use]
pub fn now_ms() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |d| d.as_millis() as u64)
}

/// RFC 3339 / ISO 8601 UTC timestamp, matching `new Date().toISOString()`.
#[must_use]
pub fn now_iso() -> String {
  iso_from_unix_ms(now_ms())
}

/// RFC 3339 UTC timestamp from epoch milliseconds (no external time crate;
/// civil-from-days algorithm from Howard Hinnant, used by chrono).
#[must_use]
pub fn iso_from_unix_ms(ms: u64) -> String {
  let secs = (ms / 1000) as i64;
  let millis = (ms % 1000) as u32;
  let days = secs.div_euclid(86_400);
  let secs_of_day = secs.rem_euclid(86_400);
  let (year, month, day) = eukhe_types::calendar::civil_from_days(days);
  let hour = secs_of_day / 3600;
  let minute = (secs_of_day % 3600) / 60;
  let second = secs_of_day % 60;
  format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// Nonnegative epoch milliseconds from a fixed-UTC timestamp prefix.
#[must_use]
pub fn iso_to_unix_ms(iso: &str) -> Option<u64> {
  u64::try_from(eukhe_types::calendar::utc_prefix_ms(iso)?).ok()
}

#[cfg(test)]
#[path = "util_tests.rs"]
mod tests;
