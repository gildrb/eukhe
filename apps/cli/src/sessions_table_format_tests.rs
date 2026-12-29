use super::*;
use eukhe_tui::width::str_width;
use serde_json::json;

const NOW_MS: u64 = 1_780_056_000_000; // 2026-05-29T12:00:00.000Z
/// Base summary: a resident idle session (TS `BASE`).
fn base_summary() -> Value {
  json!({
      "id": "s",
      "sessionId": "session-s",
      "activeSessionId": "a1",
      "cwd": "/tmp/project",
      "lifecycle": "live",
      "activity": "idle",
      "isSessionActive": false,
      "isStreaming": false,
      "isCompacting": false,
      "attachedClients": 0,
      "messageCount": 2,
      "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
      "modified": "2026-05-29T10:00:00.000Z",
  })
}

/// TS `makeSummary`: merge the overrides, then report an active turn
/// exactly when the activity is `working`.
fn make_summary(overrides: Value) -> Value {
  let mut summary = base_summary();
  if let (Value::Object(base), Value::Object(over)) = (&mut summary, overrides) {
    for (key, value) in over {
      base.insert(key, value);
    }
  }
  summary["isSessionActive"] = json!(summary["activity"] == "working");
  summary
}

/// The exact-row harness (TS `expectTable`): the rendered table must be
/// the expected rows padded to their own widest cell.
fn expect_table(case: &str, sessions: &[Value], expected_rows: &[[&str; 6]]) {
  let table = format_sessions_table(sessions, NOW_MS);
  let widths: [usize; 6] = std::array::from_fn(|column| {
    str_width(SESSIONS_HEADERS[column]).max(
      expected_rows
        .iter()
        .map(|row| str_width(row[column]))
        .max()
        .unwrap_or(0),
    )
  });
  let pad = |row: [&str; 6]| {
    row
      .iter()
      .enumerate()
      .map(|(column, cell)| {
        let pad = " ".repeat(widths[column] - str_width(cell));
        format!("{cell}{pad}")
      })
      .collect::<Vec<_>>()
      .join("  ")
  };
  let expected: Vec<String> = std::iter::once(pad(SESSIONS_HEADERS))
    .chain(expected_rows.iter().map(|row| pad(*row)))
    .collect();
  let rendered: Vec<&str> = table.lines().collect();
  assert_eq!(rendered, expected, "{case}");
}

#[test]
fn sorts_failures_first_then_recovering_then_running_then_idle_then_rest() {
  let sessions = [
    make_summary(json!({
        "sessionName": "plain-saved",
        "activeSessionId": null,
        "rosterStatus": "inactive",
    })),
    make_summary(json!({ "sessionName": "worker", "activity": "working", "isStreaming": true })),
    // The diagnostics entry is never served by the supervisor list
    // RPC; the row must keep showing the worker mark.
    make_summary(json!({
        "sessionName": "crashed",
        "workerState": "failed",
        "diagnostics": [{ "type": "error", "message": "x" }],
    })),
    make_summary(json!({ "sessionName": "sleeper", "taskState": "completed" })),
    make_summary(json!({ "sessionName": "restarting", "workerState": "recovering" })),
  ];
  expect_table(
    "sort",
    &sessions,
    &[
      ["crashed", "idle", "failed", "", "worker failed", ""],
      ["restarting", "idle", "recovering", "", "", ""],
      ["worker", "running", "thinking", "", "", ""],
      ["sleeper", "idle", "completed", "", "", ""],
      ["plain-saved", "inactive", "", "", "", ""],
    ],
  );
}

#[test]
fn measures_wide_glyph_cells_by_display_width() {
  let sessions = [
    make_summary(json!({ "sessionName": "\u{4e2d}\u{6587}" })),
    make_summary(json!({
        "sessionName": "hello",
        "summary": "\u{1f680}".repeat(40),
    })),
  ];
  let table = format_sessions_table(&sessions, NOW_MS);
  let lines: Vec<&str> = table.lines().collect();
  // Scalar-length padding would misalign the CJK name; the recap cap
  // counts display columns, pair-safe.
  assert!(lines[1].starts_with("\u{4e2d}\u{6587}   idle"), "{lines:?}");
  assert!(
    lines[2].contains(&format!("{}...", "\u{1f680}".repeat(28))),
    "{lines:?}"
  );
}
