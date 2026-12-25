use super::*;

#[test]
fn iso_matches_known_dates() {
  assert_eq!(iso_from_unix_ms(0), "1970-01-01T00:00:00.000Z");
  // 2026-09-16T00:00:00Z = 1789555200
  assert_eq!(
    iso_from_unix_ms(1_789_516_800_000),
    "2026-09-16T00:00:00.000Z"
  );
  // Leap-day boundary: 2024-02-29T23:59:59.999Z = 1709251199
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
  // A real leap day still parses: 2024-02-29T00:00:00Z = 1709164800.
  assert_eq!(
    iso_to_unix_ms("2024-02-29T00:00:00Z"),
    Some(1_709_164_800_000)
  );
}
