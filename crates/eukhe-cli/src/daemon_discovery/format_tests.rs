use super::*;

fn daemon(socket: &str, status: DaemonStatus, is_default: bool) -> DaemonInfo {
  DaemonInfo {
    socket_path: std::path::PathBuf::from(socket),
    pid: Some(42),
    uptime_seconds: Some(3_700),
    version: Some("0.1.0".to_string()),
    protocol_version: Some(7),
    schema_id: Some("schema".to_string()),
    build_id: None,
    executable_path: None,
    pid_source: Some(super::super::PidSource::Listener),
    session_count: Some(2),
    status,
    is_default,
    has_tracked_workers: None,
  }
}

#[test]
fn table_matches_the_ts_layout() {
  let table = format_daemon_list_table(
    &[
      daemon("/tmp/eukhe-1000/daemon.sock", DaemonStatus::Current, true),
      daemon("/tmp/other.sock", DaemonStatus::Stale, false),
    ],
    Styling::Plain,
  );
  // Column widths: socket 29 (the starred default path), pid 3,
  // version 7, status 7, sessions 8, uptime 6; two-space gutters.
  let expected_header = [
    ("socket", 29),
    ("pid", 3),
    ("version", 7),
    ("status", 7),
    ("sessions", 8),
    ("uptime", 6),
  ]
  .iter()
  .map(|(header, width)| format!("{header}{}", " ".repeat(width - header.len())))
  .collect::<Vec<_>>()
  .join("  ");
  let mut lines = table.split('\n');
  assert_eq!(lines.next().unwrap(), expected_header);
  assert!(lines
    .next()
    .unwrap()
    .starts_with("/tmp/eukhe-1000/daemon.sock *  42   0.1.0"));
  // The footnote names the default service.
  assert!(table.ends_with("* default background service"));
}

#[test]
fn uptime_matches_the_ts_buckets() {
  assert_eq!(format_uptime(None), "");
  assert_eq!(format_uptime(Some(59)), "59s");
  assert_eq!(format_uptime(Some(60)), "1m");
  assert_eq!(format_uptime(Some(3_700)), "1h");
  assert_eq!(format_uptime(Some(90_000)), "1d");
  assert_eq!(format_uptime(Some(700_000)), "1w");
}
