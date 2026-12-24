pub(crate) mod report;
pub(crate) mod time;

use self::report::{build_incident_report, IncidentReportOptions};
use crate::config::get_agent_dir;
use eukhe_bend::rules::shape::INCIDENT_RULES;
use eukhe_types::incident::{
  parse_incident_daemon_log_line, parse_incident_log_line, IncidentLogEntry,
};
use std::path::{Path, PathBuf};

const DEFAULT_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct IncidentCommandOptions {
  pub(crate) since: Option<String>,
  pub(crate) until: Option<String>,
  pub(crate) session: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IncidentUsageError(pub(crate) String);

impl std::fmt::Display for IncidentUsageError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.0)
  }
}

impl std::error::Error for IncidentUsageError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IncidentWindow {
  pub(crate) since_ms: i64,
  pub(crate) until_ms: i64,
}

/// # Errors
pub(crate) fn parse_incident_options(
  args: &[String],
) -> Result<IncidentCommandOptions, IncidentUsageError> {
  let mut options = IncidentCommandOptions::default();
  let mut args = args.iter().map(String::as_str);
  while let Some(arg) = args.next() {
    let (name, attached) = arg
      .split_once('=')
      .map_or((arg, None), |(name, value)| (name, Some(value)));
    let field = match name {
      "--since" => &mut options.since,
      "--until" => &mut options.until,
      "--session" => &mut options.session,
      _ => {
        return Err(IncidentUsageError(format!(
          "Unknown option for incident: {arg}"
        )))
      }
    };
    let value = attached
      .or_else(|| args.next())
      .filter(|value| !value.trim().is_empty())
      .ok_or_else(|| IncidentUsageError(format!("Option {name} requires a value.")))?;
    *field = Some(value.to_owned());
  }
  Ok(options)
}

/// # Errors
pub(crate) fn resolve_incident_window(
  options: &IncidentCommandOptions,
  now_ms: i64,
) -> Result<IncidentWindow, IncidentUsageError> {
  let since_ms = options.since.as_deref().map_or_else(
    || Ok(now_ms - DEFAULT_WINDOW_MS),
    |since| time::parse_incident_time_bound(since, now_ms, "--since"),
  )?;
  let until_ms = options.until.as_deref().map_or_else(
    || Ok(now_ms),
    |until| time::parse_incident_time_bound(until, now_ms, "--until"),
  )?;
  if until_ms <= since_ms {
    return Err(IncidentUsageError(
      "--until must be after --since.".to_string(),
    ));
  }
  Ok(IncidentWindow { since_ms, until_ms })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct IncidentLogSource {
  pub(crate) entries: Vec<IncidentLogEntry>,
  pub(crate) scanned_count: usize,
  pub(crate) skipped_count: usize,
  pub(crate) source: String,
}

fn incident_logs_dir() -> PathBuf {
  get_agent_dir().join("logs")
}

pub(crate) fn read_incident_log_entries() -> IncidentLogSource {
  let logs_dir = incident_logs_dir();
  let agent_log_path = logs_dir.join("agent.jsonl");
  let agent_log_old = PathBuf::from(format!("{}.old", agent_log_path.display()));
  let structured_files = [agent_log_old, agent_log_path]
    .into_iter()
    .filter(|path| path.exists())
    .collect::<Vec<_>>();
  let structured = scan_incident_log_files(&structured_files, parse_incident_log_line);
  let fallback = (structured.entries.is_empty())
    .then(|| newest_daemon_log_path(&logs_dir))
    .flatten()
    .map(|fallback_path| {
      scan_incident_log_files(&[fallback_path], |line| {
        parse_incident_daemon_log_line(INCIDENT_RULES, line)
      })
    });
  fallback
    .filter(|fallback| !fallback.entries.is_empty())
    .unwrap_or(structured)
}

fn scan_incident_log_files(
  files: &[PathBuf],
  parse: impl Fn(&str) -> Option<IncidentLogEntry>,
) -> IncidentLogSource {
  let contents: Vec<String> = files
    .iter()
    .filter_map(|path| std::fs::read(path).ok())
    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    .collect();
  let lines: Vec<&str> = contents
    .iter()
    .flat_map(|content| content.split('\n'))
    .filter(|line| !line.trim().is_empty())
    .collect();
  let scanned_count = lines.len();
  let entries: Vec<IncidentLogEntry> = lines.iter().filter_map(|line| parse(line)).collect();
  IncidentLogSource {
    skipped_count: scanned_count - entries.len(),
    entries,
    scanned_count,
    source: files
      .iter()
      .map(|path| path.display().to_string())
      .collect::<Vec<_>>()
      .join(", "),
  }
}

fn newest_daemon_log_path(logs_dir: &Path) -> Option<PathBuf> {
  std::fs::read_dir(logs_dir)
    .ok()?
    .filter_map(Result::ok)
    .filter(|entry| is_daemon_log_file_name(&entry.file_name().to_string_lossy()))
    .filter_map(|entry| {
      let path = entry.path();
      let stat = std::fs::metadata(&path).ok()?;
      stat
        .is_file()
        .then(|| mtime_ms(&stat).map(|mtime| (path, mtime)))
        .flatten()
    })
    .min_by_key(|(_, mtime)| std::cmp::Reverse(*mtime))
    .map(|(path, _)| path)
}

fn is_daemon_log_file_name(name: &str) -> bool {
  let Some(stem) = name.strip_suffix(".log") else {
    return false;
  };
  let bytes = stem.as_bytes();
  if bytes.len() < 9 {
    return false;
  }
  let hash = &bytes[bytes.len() - 8..];
  hash.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) && bytes[bytes.len() - 9] == b'.'
}

fn mtime_ms(stat: &std::fs::Metadata) -> Option<i128> {
  let modified = stat.modified().ok()?;
  Some(modified.duration_since(std::time::UNIX_EPOCH).map_or_else(
    |error| -(error.duration().as_millis() as i128),
    |duration| duration.as_millis() as i128,
  ))
}

/// # Errors
pub(crate) fn incident_report_text(
  options: &IncidentCommandOptions,
  window: Option<IncidentWindow>,
  now_ms: i64,
) -> Result<Option<String>, IncidentUsageError> {
  let IncidentWindow { since_ms, until_ms } = if let Some(window) = window {
    window
  } else {
    resolve_incident_window(options, now_ms)?
  };
  let log_source = read_incident_log_entries();
  let report = (log_source.scanned_count != 0).then(|| {
    build_incident_report(
      &log_source.entries,
      &IncidentReportOptions {
        since_ms,
        until_ms,
        session: options.session.clone(),
        source: Some(log_source.source),
        scanned_count: Some(log_source.scanned_count),
        skipped_count: Some(log_source.skipped_count),
        styling: crate::styling::Styling::for_stdout(),
      },
    )
  });
  Ok(report.map(|report| report.text))
}

/// # Errors
pub(crate) fn run_incident(
  options: &IncidentCommandOptions,
  window: Option<IncidentWindow>,
) -> Result<(), IncidentUsageError> {
  let now_ms = crate::util_time::now_ms() as i64;
  if let Some(text) = incident_report_text(options, window, now_ms)? {
    println!("{text}");
  } else {
    println!(
      "No daemon logs found under {}.",
      incident_logs_dir().display()
    );
  }
  Ok(())
}

#[cfg(test)]
mod tests {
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
    let now_ms = 1_789_597_800_000i64;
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
    assert!(is_daemon_log_file_name("custom-daemon.a1b2c3d4.log"));
    assert!(!is_daemon_log_file_name("agent.jsonl"));
    assert!(!is_daemon_log_file_name("agent.jsonl.old"));
    assert!(!is_daemon_log_file_name("daemon.sock.log"));
    assert!(!is_daemon_log_file_name("daemon.sock.98ED5CB2.log"));
    assert!(is_daemon_log_file_name(".98ed5cb2.log"));
  }
}

#[cfg(test)]
#[path = "source_tests.rs"]
mod source_tests;
