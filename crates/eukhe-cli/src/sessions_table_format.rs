use eukhe_tui::ansi::strip_ansi;
use eukhe_tui::info_commands::js_to_fixed;
use eukhe_tui::width::truncate_to_width;
use eukhe_types::daemon::agent_roster::{
  classify_summary_value, session_activity_detail, AgentRosterStatus, SessionActivityOptions,
};
use serde::Deserialize;
use serde_json::Value;

use crate::daemon_session_list::{format_session_age, format_session_display_id, string_field};

/// Display-width cap for free-text cells (names, recaps, error text) so one
/// long line never stretches the row; wide glyphs count as their terminal
/// columns (TS `MAX_CELL_CHARS`).
const MAX_CELL_CHARS: usize = 60;

/// The sessions table's columns.
const SESSIONS_HEADERS: [&str; 6] = ["name", "status", "activity", "last heard", "error", "usage"];

/// One-line-per-agent operator table for `eukhe sessions` (TS
/// `formatSessionsTable`).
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

/// Failures first, then recovering/running, then idle, then everything else
/// (TS `sessionsSortKey`); the sort is stable so equal-key rows keep their
/// roster order.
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

/// The exceptional ledger marks a row's `statusLabel` or `workerState`
/// may carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LedgerMark {
  Failed,
  Recovering,
  Queued,
  /// Any other word, or none.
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

/// The roster status a row sorts by: the wire's when it carries one (a
/// word this build does not know is `None`), else the shared formula.
fn sessions_roster_rank(summary: &Value) -> Option<AgentRosterStatus> {
  summary
    .get("rosterStatus")
    .filter(|status| status.is_string())
    .map_or_else(
      || Some(classify_summary_value(summary, false)),
      |status| AgentRosterStatus::deserialize(status).ok(),
    )
}

/// The roster status of one row (TS `sessionRosterStatus`): the ledger's
/// classification when the wire carries it, else the shared formula.
fn sessions_roster_status(summary: &Value) -> &str {
  string_field(summary, "rosterStatus").unwrap_or_else(|| {
    match classify_summary_value(summary, false) {
      AgentRosterStatus::Running => "running",
      AgentRosterStatus::Idle => "idle",
      AgentRosterStatus::Inactive => "inactive",
    }
  })
}

/// The status column (TS `sessionsStatusLabel`): an exceptional ledger mark
/// overrides the plain roster status.
fn sessions_status_label(summary: &Value) -> &str {
  string_field(summary, "statusLabel").unwrap_or_else(|| sessions_roster_status(summary))
}

/// The activity column (TS `sessionActivityCell`): the shared branch
/// table's detail, with the session recap after a separator when one
/// exists. The table's knobs: the heartbeat mark is just "heartbeat" (no
/// countdown; a static table has no live next-run timer) and the idle
/// fallback is empty (the status column already says idle).
fn session_activity_cell(summary: &Value) -> String {
  let detail = session_activity_detail(
    summary,
    &SessionActivityOptions {
      heartbeat_label: "heartbeat".to_string(),
      idle_label: String::new(),
    },
  );
  let recap = compact_cell_text(string_field(summary, "summary"));
  // TS filters the empty parts before joining, so an idle session with a
  // recap renders the recap alone, no leading separator.
  [(!detail.is_empty()).then_some(detail), recap]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" - ")
}

/// The name cell (TS `sessionNameCell`): names are user-provided; sanitize
/// them and fall back to the display id when sanitizing leaves nothing.
///
/// # Panics
///
/// Panics when the summary carries no `id`: the table only reads rows the
/// summary guard validated, and the guard requires it.
fn session_name_cell(summary: &Value) -> String {
  let id = string_field(summary, "id").expect("validated summary carries id");
  compact_cell_text(string_field(summary, "sessionName"))
    .unwrap_or_else(|| format_session_display_id(id))
}

/// The error column (TS `sessionErrorCell`): the worker failure mark or the
/// model fallback notice; rows that report neither keep the cell empty.
fn session_error_cell(summary: &Value) -> Option<String> {
  let failed = LedgerMark::of(string_field(summary, "statusLabel")) == LedgerMark::Failed
    || LedgerMark::of(string_field(summary, "workerState")) == LedgerMark::Failed;
  failed
    .then(|| "worker failed".to_string())
    .or_else(|| compact_cell_text(string_field(summary, "modelFallbackMessage")))
}

/// The usage column (TS `formatUsageCell`): tokens in/out plus spend.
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

/// Token counts at k/m/b scale with one decimal (TS `formatTokenCount`).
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

/// All free-text cells (names, recaps, error notices) share one sanitizer
/// (TS `compactCellText`): strip ANSI escapes and the C0/C1 controls the
/// strip misses, then compact whitespace, so no cell can clear the screen,
/// move the cursor, restyle later columns, or add table lines. The result
/// is `None` when nothing visible remains.
fn compact_cell_text(value: Option<&str>) -> Option<String> {
  let stripped = strip_ansi(value.unwrap_or_default());
  let mut compacted = String::with_capacity(stripped.len());
  let mut pending_space = false;
  for c in stripped.chars() {
    if is_stripped_control(c) {
      continue;
    }
    // Bidi and zero-width format characters spoof or hide text; the
    // table cell drops them like any other control.
    if crate::sanitize::is_invisible_format(c) {
      continue;
    }
    // The JS `\s` class also counts the zero-width no-break space.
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

/// The C0/C1 controls that `stripAnsi` misses and whitespace compaction
/// cannot remove (TS `CONTROL_CHARACTERS`).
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
