use super::*;

#[test]
fn parses_separated_and_equals_attached_values() {
  let args: Vec<String> = ["--since", "20:02", "--until=21:00", "--session", "abc"]
    .iter()
    .map(std::string::ToString::to_string)
    .collect();
  assert_eq!(
    parse_incident_options(&args).expect("options"),
    IncidentCommandOptions {
      since: Some("20:02".to_string()),
      until: Some("21:00".to_string()),
      session: Some("abc".to_string()),
    }
  );
  assert_eq!(
    parse_incident_options(&[]).expect("options"),
    IncidentCommandOptions::default()
  );
}

#[test]
fn rejects_unknown_missing_and_empty_values() {
  fn options(args: &[&str]) -> Result<IncidentCommandOptions, IncidentUsageError> {
    let args: Vec<String> = args.iter().map(std::string::ToString::to_string).collect();
    parse_incident_options(&args)
  }
  assert!(options(&["--json"]).is_err());
  assert!(options(&["extra"]).is_err());
  assert!(options(&["--since"]).is_err());
  assert!(options(&["--since", ""]).is_err());
  assert!(options(&["--since="]).is_err());
  assert!(options(&["--session", "  "]).is_err());
  assert_eq!(
    options(&["--json"]).unwrap_err().to_string(),
    "Unknown option for incident: --json"
  );
  assert_eq!(
    options(&["--since"]).unwrap_err().to_string(),
    "Option --since requires a value."
  );
}

#[test]
fn resolves_the_default_window_and_rejects_unordered_bounds() {
  let now_ms = 1_789_597_800_000i64; // 2026-09-16T22:30:00Z
  let window = resolve_incident_window(&IncidentCommandOptions::default(), now_ms)
    .expect("the default window");
  assert_eq!(
    window,
    IncidentWindow {
      since_ms: now_ms - DEFAULT_WINDOW_MS,
      until_ms: now_ms,
    }
  );
  let unordered = IncidentCommandOptions {
    since: Some("2026-09-10T20:30".to_string()),
    until: Some("2026-09-10T20:00".to_string()),
    session: None,
  };
  assert_eq!(
    resolve_incident_window(&unordered, now_ms)
      .unwrap_err()
      .to_string(),
    "--until must be after --since."
  );
}

#[test]
fn daemon_log_file_names_match_the_hash_suffix() {
  assert!(is_daemon_log_file_name("daemon.sock.98ed5cb2.log"));
  assert!(is_daemon_log_file_name("old-sock.a1b2c3d4.log"));
  // A custom socket basename without `.sock`.
  assert!(is_daemon_log_file_name("custom-daemon.a1b2c3d4.log"));
  assert!(!is_daemon_log_file_name("agent.jsonl"));
  assert!(!is_daemon_log_file_name("agent.jsonl.old"));
  assert!(!is_daemon_log_file_name("daemon.sock.log"));
  assert!(!is_daemon_log_file_name("daemon.sock.98ED5CB2.log"));
  // The TS pattern needs only `.` + 8 hex before `.log`, so a bare
  // hash-only name matches too.
  assert!(is_daemon_log_file_name(".98ed5cb2.log"));
}
