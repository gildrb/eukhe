use super::*;

#[test]
fn bounds_and_log_timestamps_differ_in_precision_and_date_only_zones() {
  let fine = "1970-01-01T00:00:00.1234Z";
  assert_eq!(timestamp_to_ms(fine), Some(123));
  assert_eq!(time_bound_ms(fine, 0), None);
  assert_eq!(timestamp_to_ms("1970-01-01+01"), None);
  assert_eq!(time_bound_ms("1970-01-01+01", 0), Some(-3_600_000));
}

#[test]
fn timestamp_parses_the_daemon_shapes() {
  assert_eq!(
    timestamp_to_ms("2026-09-10T20:00:00.000Z"),
    Some(1_789_070_400_000)
  );
  // The motivating incident's window (the TS test's `Date.parse`
  // ground truth).
  assert_eq!(
    timestamp_to_ms("2026-09-10T20:00:00Z"),
    Some(1_789_070_400_000)
  );
  // Date-only is UTC midnight.
  assert_eq!(timestamp_to_ms("2026-09-10"), Some(1_788_998_400_000));
  // Fractional seconds scale.
  assert_eq!(
    timestamp_to_ms("2026-09-10T20:00:00.7Z"),
    Some(1_789_070_400_700)
  );
  assert_eq!(
    timestamp_to_ms("2026-09-10T20:00:00.764Z"),
    Some(1_789_070_400_764)
  );
  // A zone offset shifts.
  assert_eq!(
    timestamp_to_ms("2026-09-10T22:02+02:00"),
    Some(1_789_070_520_000)
  );
  assert_eq!(
    timestamp_to_ms("2026-09-10T22:02+0200"),
    Some(1_789_070_520_000)
  );
  // Pre-epoch timestamps stay exact.
  assert_eq!(timestamp_to_ms("1969-12-31T23:59:59.999Z"), Some(-1));
}

#[test]
fn timestamp_rejects_impossible_and_malformed_values() {
  assert_eq!(timestamp_to_ms("not-a-timestamp"), None);
  assert_eq!(timestamp_to_ms(""), None);
  assert_eq!(timestamp_to_ms("2026-13-01"), None);
  assert_eq!(timestamp_to_ms("2026-09-32"), None);
  assert_eq!(timestamp_to_ms("2026-02-31T00:00:00Z"), None);
  assert_eq!(timestamp_to_ms("2026-09-10T25:00:00Z"), None);
  assert_eq!(timestamp_to_ms("2026-09-10T20:00:00."), None);
  assert_eq!(timestamp_to_ms("2026-09-10T20:00:00+25:00"), None);
  assert_eq!(timestamp_to_ms("2026-09-10T20:00:00+02:60"), None);
}

#[test]
fn log_line_parses_the_structured_record() {
  let entry = parse_incident_log_line(
            r#"{"ts":"2026-09-10T20:02:53.374Z","level":"error","component":"ai.provider","pid":53615,"msg":"provider stream failure","kind":"rate_limit","status":429}"#,
        )
        .expect("valid line");
  assert_eq!(entry.time_ms, 1_789_070_573_374);
  assert_eq!(entry.level, LogLevel::parse("error"));
  assert_eq!(entry.component, "ai.provider");
  assert_eq!(entry.pid, Some(53615));
  assert_eq!(entry.socket_path, None);
  assert_eq!(
    entry.fields.get("kind").and_then(serde_json::Value::as_str),
    Some("rate_limit")
  );
  assert_eq!(
    entry
      .fields
      .get("status")
      .and_then(serde_json::Value::as_i64),
    Some(429)
  );
}

#[test]
fn log_line_defaults_level_and_component() {
  let entry =
    parse_incident_log_line(r#"{"ts":"2026-09-10T20:00:00Z","msg":"hi"}"#).expect("valid line");
  assert_eq!(entry.level, LogLevel::Warn);
  assert_eq!(entry.component, "unknown");
}

#[test]
fn log_line_skips_malformed_records() {
  assert!(parse_incident_log_line("").is_none());
  assert!(parse_incident_log_line("   ").is_none());
  assert!(parse_incident_log_line("this is not json").is_none());
  assert!(parse_incident_log_line(r#"{"noTs":true,"msg":"missing ts"}"#).is_none());
  assert!(parse_incident_log_line(r#"{"ts":123,"msg":"ts must be a string"}"#).is_none());
  assert!(parse_incident_log_line(r#"{"ts":"garbage","msg":true}"#).is_none());
  assert!(parse_incident_log_line(r#"{"ts":"2026-09-10T20:00:00Z"}"#).is_none());
  assert!(parse_incident_log_line(r#"["an","array"]"#).is_none());
}
