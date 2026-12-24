use std::time::{SystemTime, UNIX_EPOCH};

#[must_use]
pub fn new_display_id() -> String {
  let mut simple = uuid::Uuid::new_v4().simple().to_string();
  simple.split_off(simple.len() - 12)
}

#[must_use]
pub fn now_ms() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |d| d.as_millis() as u64)
}

#[must_use]
pub fn now_iso() -> String {
  iso_from_unix_ms(now_ms())
}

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

#[must_use]
pub fn iso_to_unix_ms(iso: &str) -> Option<u64> {
  u64::try_from(eukhe_types::calendar::utc_prefix_ms(iso)?).ok()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn iso_matches_known_dates() {
    assert_eq!(iso_from_unix_ms(0), "1970-01-01T00:00:00.000Z");
    assert_eq!(
      iso_from_unix_ms(1_789_516_800_000),
      "2026-09-16T00:00:00.000Z"
    );
    assert_eq!(
      iso_from_unix_ms(1_709_251_199_999),
      "2024-02-29T23:59:59.999Z"
    );
  }

  #[test]
  fn iso_rejects_impossible_calendar_dates() {
    assert_eq!(iso_to_unix_ms("2026-02-31T00:00:00Z"), None);
    assert_eq!(iso_to_unix_ms("2023-02-29T00:00:00Z"), None);
    assert_eq!(iso_to_unix_ms("2026-04-31T00:00:00Z"), None);
    assert_eq!(
      iso_to_unix_ms("2024-02-29T00:00:00Z"),
      Some(1_709_164_800_000)
    );
  }
}
