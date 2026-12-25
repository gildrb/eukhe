use super::*;
use crate::element::{self, Tick};
use crate::theme::{ColorMode, Theme};

fn text(element: &Element, width: usize) -> Vec<String> {
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  element::render(element, &theme, width, Tick(0))
    .iter()
    .map(|row| row.iter().map(|s| s.content.as_str()).collect::<String>())
    .collect()
}

fn row(argument: &str, error: Option<&str>) -> SummaryRow<'static> {
  SummaryRow {
    status: if error.is_some() {
      Status::Error
    } else {
      Status::Done
    },
    name: "bash",
    argument: argument.to_string(),
    results: vec![("82 lines".to_string(), ThemeColor::Dim)],
    duration: Some("0.1s".to_string()),
    error: error.map(str::to_string),
  }
}

#[test]
fn the_argument_shrinks_before_the_counts_and_the_duration() {
  let long = "grep -n ".to_string() + &"x".repeat(100) + " src/media.ts";
  let rows = text(&row(&long, None).element(60), 60);
  assert_eq!(rows.len(), 1, "{rows:?}");
  let rendered = rows[0].trim_end();
  assert!(rendered.ends_with(" - 82 lines - 0.1s"), "{rendered:?}");
  assert!(rendered.contains("..."), "{rendered:?}");
  assert!(str_width(rendered) <= 60, "{rendered:?}");
}

#[test]
fn a_long_error_keeps_a_minimum_argument_and_truncates_itself() {
  let error = "the user denied it. ".repeat(6);
  let rows = text(
    &row("ls -la /tmp/ref-super.png", Some(&error)).element(60),
    60,
  );
  assert_eq!(rows.len(), 1, "{rows:?}");
  let rendered = rows[0].trim_end();
  assert!(
    rendered.starts_with("   x  bash  ls -la /t..."),
    "{rendered:?}"
  );
  assert!(
    rendered.contains(" - 82 lines - 0.1s - the user"),
    "{rendered:?}"
  );
  assert!(str_width(rendered) <= 60, "{rendered:?}");
}

/// The tool name sits in the same column under every status mark:
/// the one-cell `x` and the working icon pad to the width of `ok`.
#[test]
fn every_status_mark_aligns_the_tool_name() {
  let column = |status: Status, error: Option<&str>| {
    let rows = text(
      &SummaryRow {
        status,
        name: "bash",
        argument: "ls".to_string(),
        results: Vec::new(),
        duration: None,
        error: error.map(str::to_string),
      }
      .element(60),
      60,
    );
    rows[0].find("bash").unwrap_or_else(|| panic!("{rows:?}"))
  };
  assert_eq!(
    [
      column(Status::Done, None),
      column(Status::Error, Some("ENOENT")),
      column(Status::Running, None),
      column(Status::Queued, None),
      column(Status::Aborted, None),
    ],
    [6; 5]
  );
}

#[test]
fn counts_and_first_lines() {
  assert_eq!(line_count(""), None);
  assert_eq!(line_count("\n  \n"), None);
  assert_eq!(line_count("one"), Some("1 line".to_string()));
  assert_eq!(line_count("one\n\ntwo\n"), Some("2 lines".to_string()));
  assert_eq!(first_line("\n  ls -la  \nrm x"), "ls -la");
  assert_eq!(first_line("   "), "");
}

fn quoted(text: &str, failed: bool) -> Vec<String> {
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  let mut rows = Vec::new();
  if failed {
    failed_output_rows(&mut rows, text, &theme, 60);
  } else {
    output_rows(&mut rows, text, ThemeColor::ToolOutput, &theme, 60);
  }
  rows
    .iter()
    .flat_map(|row| self::text(row, 60))
    .map(|row| row.trim_end().to_string())
    .collect()
}

#[test]
fn a_failed_output_shows_its_head_and_tail_behind_the_bar() {
  let short = "one\n\nthree";
  assert_eq!(
    quoted(short, true),
    ["      | one", "      |", "      | three"]
  );
  let long = (1..=9)
    .map(|n| format!("line {n}"))
    .collect::<Vec<_>>()
    .join("\n");
  assert_eq!(
    quoted(&long, true),
    [
      "      | line 1",
      "      | line 2",
      "      | ... +4 lines (Ctrl+O)",
      "      | line 7",
      "      | line 8",
      "      | line 9",
    ]
  );
  assert_eq!(quoted(&long, false).len(), 9);
}

#[test]
fn wrapped_output_keeps_the_bar() {
  let rows = quoted(&"word ".repeat(20), false);
  assert!(rows.len() > 1, "{rows:?}");
  assert!(
    rows.iter().all(|row| row.starts_with("      | ")),
    "{rows:?}"
  );
}

#[test]
fn arguments_render_as_key_value_rows() {
  let mut rows = Vec::new();
  argument_rows(
    &mut rows,
    &serde_json::json!({ "path": "src/a.rs", "limit": 3, "input": "one\ntwo", "i": "x" }),
    &["i"],
  );
  let rendered: Vec<String> = rows
    .iter()
    .flat_map(|row| text(row, 60))
    .map(|row| row.trim_end().to_string())
    .collect();
  assert_eq!(
    rendered,
    [
      "      path: src/a.rs",
      "      limit: 3",
      "      input: one",
      "             two",
    ]
  );
}
