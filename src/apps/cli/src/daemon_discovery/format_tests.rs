use super::*;

#[test]
fn uptime_matches_the_ts_buckets() {
  assert_eq!(format_uptime(None), "");
  assert_eq!(format_uptime(Some(59)), "59s");
  assert_eq!(format_uptime(Some(60)), "1m");
  assert_eq!(format_uptime(Some(3_700)), "1h");
  assert_eq!(format_uptime(Some(90_000)), "1d");
  assert_eq!(format_uptime(Some(700_000)), "1w");
}
