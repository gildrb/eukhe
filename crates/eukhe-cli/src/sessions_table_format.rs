use eukhe_tui::ansi::strip_ansi;
use eukhe_tui::info_commands::js_to_fixed;
use eukhe_tui::width::truncate_to_width;
use eukhe_types::daemon::agent_roster::{
  classify_summary_value, session_activity_detail, AgentRosterStatus, SessionActivityOptions,
};
use serde::Deserialize;
use serde_json::Value;

use crate::daemon_session_list::{format_session_age, format_session_display_id, string_field};

const MAX_CELL_CHARS: usize = 60;

const SESSIONS_HEADERS: [&str; 6] = ["name", "status", "activity", "last heard", "error", "usage"];

pub(crate) fn format_sessions_table(sessions: &[Value], now_ms: u64) -> String {
  let mut sorted: Vec<_> = sessions.iter().collect();
  sorted.sort_by_key(|summary| sessions_sort_key(summary));
  let rows: Vec<[String; 6]> = sorted
    .iter()
    .map(|summary| {
      [
        truncate_cell(&session_name_cell(summary)),
        sessions_status_label(summary).to_string(),
        truncate_cell(&session_activity_cell(summary)),
        format_session_age(string_field(summary, "lastHeardFromAt"), now_ms),
        truncate_cell(&session_error_cell(summary).unwrap_or_default()),
        format_usage_cell(summary.get("usage")),
      ]
    })
    .collect();
  crate::table::format_table(&SESSIONS_HEADERS, &rows)
}

fn sessions_sort_key(summary: &Value) -> u8 {
  let label = LedgerMark::of(string_field(summary, "statusLabel"));
  let worker = LedgerMark::of(string_field(summary, "workerState"));
  let roster = sessions_roster_rank(summary);
  match (label, worker, roster) {
    (LedgerMark::Failed, _, _) | (_, LedgerMark::Failed, _) => 0,
    (LedgerMark::Recovering, _, _) | (_, LedgerMark::Recovering, _) => 1,
    (LedgerMark::Queued, _, _) | (_, _, Some(AgentRosterStatus::Running)) => 2,
    (_, _, Some(AgentRosterStatus::Idle)) => 3,
    (_, _, Some(AgentRosterStatus::Inactive) | None) => 4,
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LedgerMark {
  Failed,
  Recovering,
  Queued,
  Other,
}

impl LedgerMark {
  fn of(word: Option<&str>) -> Self {
    const MARKS: [(&str, LedgerMark); 3] = [
      ("failed", LedgerMark::Failed),
      ("recovering", LedgerMark::Recovering),
      ("queued", LedgerMark::Queued),
    ];
    word
      .and_then(|word| {
        MARKS
          .iter()
          .find_map(|&(name, mark)| (word == name).then_some(mark))
      })
      .unwrap_or(Self::Other)
  }
}

fn sessions_roster_rank(summary: &Value) -> Option<AgentRosterStatus> {
  summary
    .get("rosterStatus")
    .filter(|status| status.is_string())
    .map_or_else(
      || Some(classify_summary_value(summary, false)),
      |status| AgentRosterStatus::deserialize(status).ok(),
    )
}

fn sessions_roster_status(summary: &Value) -> &str {
  string_field(summary, "rosterStatus").unwrap_or_else(|| {
    match classify_summary_value(summary, false) {
      AgentRosterStatus::Running => "running",
      AgentRosterStatus::Idle => "idle",
      AgentRosterStatus::Inactive => "inactive",
    }
  })
}

fn sessions_status_label(summary: &Value) -> &str {
  string_field(summary, "statusLabel").unwrap_or_else(|| sessions_roster_status(summary))
}

fn session_activity_cell(summary: &Value) -> String {
  let detail = session_activity_detail(
    summary,
    &SessionActivityOptions {
      heartbeat_label: "heartbeat".to_string(),
      idle_label: String::new(),
    },
  );
  let recap = compact_cell_text(string_field(summary, "summary"));
  [(!detail.is_empty()).then_some(detail), recap]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" - ")
}

/// # Panics
fn session_name_cell(summary: &Value) -> String {
  let id = string_field(summary, "id").expect("validated summary carries id");
  compact_cell_text(string_field(summary, "sessionName"))
    .unwrap_or_else(|| format_session_display_id(id))
}

fn session_error_cell(summary: &Value) -> Option<String> {
  let failed = LedgerMark::of(string_field(summary, "statusLabel")) == LedgerMark::Failed
    || LedgerMark::of(string_field(summary, "workerState")) == LedgerMark::Failed;
  failed
    .then(|| "worker failed".to_string())
    .or_else(|| compact_cell_text(string_field(summary, "modelFallbackMessage")))
}

fn format_usage_cell(usage: Option<&Value>) -> String {
  let Some(usage) = usage else {
    return String::new();
  };
  let input_tokens = usage
    .get("inputTokens")
    .and_then(Value::as_u64)
    .unwrap_or_default();
  let output_tokens = usage
    .get("outputTokens")
    .and_then(Value::as_u64)
    .unwrap_or_default();
  let cost = usage
    .get("cost")
    .and_then(Value::as_f64)
    .unwrap_or_default();
  format!(
    "{}/{} ${}",
    format_token_count(input_tokens),
    format_token_count(output_tokens),
    js_to_fixed(cost, 2)
  )
}

fn format_token_count(tokens: u64) -> String {
  if tokens < 1_000 {
    return tokens.to_string();
  }
  let (divisor, suffix) = if tokens < 1_000_000 {
    (1_000_f64, "k")
  } else if tokens < 1_000_000_000 {
    (1_000_000_f64, "m")
  } else {
    (1_000_000_000_f64, "b")
  };
  format!("{}{suffix}", js_to_fixed(tokens as f64 / divisor, 1))
}

fn compact_cell_text(value: Option<&str>) -> Option<String> {
  let stripped = strip_ansi(value.unwrap_or_default());
  let mut compacted = String::with_capacity(stripped.len());
  let mut pending_space = false;
  for c in stripped.chars() {
    if is_stripped_control(c) {
      continue;
    }
    if crate::sanitize::is_invisible_format(c) {
      continue;
    }
    if c.is_whitespace() || c == '\u{feff}' {
      pending_space = true;
      continue;
    }
    if pending_space {
      compacted.push(' ');
      pending_space = false;
    }
    compacted.push(c);
  }
  let text = compacted.trim();
  (!text.is_empty()).then(|| text.to_string())
}

fn is_stripped_control(c: char) -> bool {
  let code = c as u32;
  code <= 0x08 || (0x0e..=0x1f).contains(&code) || (0x7f..=0x9f).contains(&code)
}

fn truncate_cell(value: &str) -> String {
  truncate_to_width(value, MAX_CELL_CHARS, "...")
}

#[cfg(test)]
#[path = "sessions_table_format_tests.rs"]
mod tests;
