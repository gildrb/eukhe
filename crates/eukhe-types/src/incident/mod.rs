mod anomaly;
mod classify;
mod parse;
mod rules;

pub use anomaly::{
  compute_incident_anomalies, format_incident_duration, latest_incident_stall_timeout_by_subject,
};
pub use classify::{
  classify_incident_entry, collect_incident_events, collect_worker_pid_map,
  worker_id_from_socket_path, WorkerPidMap, WorkerPidSighting,
};
pub use parse::{
  parse_incident_daemon_log_line, parse_incident_log_line, time_bound_ms, timestamp_to_ms,
  utc_parts,
};
pub use rules::{IncidentRules, IncidentShape, ShapeFit};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IncidentSeverity {
  Critical,
  Error,
  Warn,
  Info,
}

impl IncidentSeverity {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      IncidentSeverity::Critical => "critical",
      IncidentSeverity::Error => "error",
      IncidentSeverity::Warn => "warn",
      IncidentSeverity::Info => "info",
    }
  }
}

impl IncidentSeverity {
  #[must_use]
  pub fn rank(self) -> u8 {
    match self {
      IncidentSeverity::Critical => 3,
      IncidentSeverity::Error => 2,
      IncidentSeverity::Warn => 1,
      IncidentSeverity::Info => 0,
    }
  }
}

impl std::fmt::Display for IncidentSeverity {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.pad(self.as_str())
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IncidentCategory {
  Supervisor,
  Anomaly,
  Recovery,
}

impl IncidentCategory {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      IncidentCategory::Supervisor => "supervisor",
      IncidentCategory::Anomaly => "anomaly",
      IncidentCategory::Recovery => "recovery",
    }
  }
}

crate::pi_ai::open_string_enum! {
    pub enum EventClass {
        Timeout => "timeout",
        CommandFailure => "command-failure",
        Auth => "auth",
        Diagnostic => "diagnostic",
        Anomaly => "anomaly",
        Provider => "provider",
        WorkerStart => "worker-start",
        WorkerStop => "worker-stop",
        WorkerCrash => "worker-crash",
        WorkerPassivation => "worker-passivation",
        WorkerStderr => "worker-stderr",
        SupervisorStart => "supervisor-start",
        SupervisorAction => "supervisor-action",
        RecoveryReplay => "recovery-replay",
        RecoveryFailure => "recovery-failure",
        RecoveryAction => "recovery-action",
    }
}

crate::pi_ai::open_string_enum! {
    pub enum LogLevel {
        Warn => "warn",
        Error => "error",
        Info => "info",
        Debug => "debug",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct IncidentLogEntry {
  pub time_ms: i64,
  pub level: LogLevel,
  pub component: String,
  pub msg: String,
  pub socket_path: Option<String>,
  pub pid: Option<i64>,
  pub fields: crate::JsonMap,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IncidentEvent {
  pub time_ms: i64,
  pub severity: IncidentSeverity,
  pub category: IncidentCategory,
  pub event_class: EventClass,
  pub subject: String,
  pub summary: String,
  pub tokens: Vec<String>,
}

pub const TIMEOUT_STALL_WINDOW_MS: i64 = 30 * 60 * 1000;

pub(crate) const STALL_GAP_MS: i64 = 10 * 60 * 1000;

pub(crate) const ERROR_BURST_THRESHOLD: usize = 3;

pub(crate) const ERROR_BURST_WINDOW_MS: i64 = 10 * 60 * 1000;

pub(crate) const SUMMARY_TRUNCATION: usize = 120;

pub(crate) const RECOVERY_BREAKDOWN_LIMIT: usize = 4;

pub(crate) fn burst_classes() -> &'static [EventClass] {
  &[
    EventClass::CommandFailure,
    EventClass::Auth,
    EventClass::Diagnostic,
  ]
}

pub(crate) fn lifecycle_classes() -> &'static [EventClass] {
  &[
    EventClass::WorkerStart,
    EventClass::WorkerStop,
    EventClass::WorkerCrash,
    EventClass::WorkerPassivation,
  ]
}

pub(crate) fn first_line(text: &str) -> &str {
  text.split('\n').next().unwrap_or("").trim()
}

pub(crate) fn truncate_text(text: &str, max: usize) -> String {
  let trimmed = text.trim();
  if trimmed.chars().count() <= max {
    return trimmed.to_string();
  }
  let cut: String = trimmed.chars().take(max).collect();
  format!("{cut}...")
}

pub(crate) fn error_message(message: &str) -> &str {
  if let Some(rest) = message.strip_prefix("Error:") {
    rest.trim_start()
  } else {
    message
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn first_line_trims_the_tail() {
    assert_eq!(first_line("line one\nline two\n"), "line one");
    assert_eq!(first_line("  padded  "), "padded");
  }

  #[test]
  fn truncate_marks_the_cut() {
    assert_eq!(truncate_text("short", 10), "short");
    assert_eq!(truncate_text("  a long summary  ", 7), "a long ...");
  }

  #[test]
  fn error_prefix_strips_only_the_prefix() {
    assert_eq!(error_message("Error: boom"), "boom");
    assert_eq!(error_message("boom"), "boom");
  }
}

#[cfg(test)]
mod open_enum_tests {
  use super::{EventClass, LogLevel};

  #[test]
  fn event_class_round_trips_kebab_words() {
    let known = EventClass::parse("command-failure");
    assert_eq!(known, EventClass::CommandFailure);
    assert_eq!(
      serde_json::to_string(&known).expect("serialize"),
      "\"command-failure\""
    );
    let unknown = EventClass::parse("worker-freeze");
    assert_eq!(unknown, EventClass::Other("worker-freeze".to_owned()));
    assert_eq!(
      serde_json::to_string(&unknown).expect("serialize"),
      "\"worker-freeze\""
    );
  }

  #[test]
  fn log_level_round_trips_known_and_unknown_words() {
    let known = LogLevel::parse("error");
    assert_eq!(known, LogLevel::Error);
    assert_eq!(known.as_str(), "error");
    let unknown = LogLevel::parse("trace");
    assert_eq!(unknown, LogLevel::Other("trace".to_owned()));
    assert_eq!(unknown.as_str(), "trace");
  }
}
