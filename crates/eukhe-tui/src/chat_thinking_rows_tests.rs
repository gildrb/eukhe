use super::*;
use crate::theme::ColorMode;

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn text_of(rows: &[Line]) -> Vec<String> {
  rows
    .iter()
    .map(|row| {
      let text: String = row.iter().map(|span| span.content.as_str()).collect();
      crate::ansi::strip_ansi(&text).trim_end().to_string()
    })
    .collect()
}

fn assistant(streaming: bool, thinking: &str) -> AssistantMessage {
  AssistantMessage {
    blocks: vec![MessageBlock::Thinking(thinking.into())],
    has_tool_calls: false,
    streaming,
    error: None,
    aborted: false,
  }
}

fn render(message: &AssistantMessage, detail: Detail) -> Vec<String> {
  text_of(&render_assistant(
    message,
    detail,
    &theme(),
    "  ",
    80,
    &mut crate::markdown::MarkdownBlockCache::default(),
  ))
}

/// Six one-line paragraphs: every detail level renders the block as
/// its one summary row, live and settled alike.
#[test]
fn thinking_is_one_row_at_the_collapsed_levels() {
  let thinking = "one\n\ntwo\n\nthree\n\nfour\n\nfive\n\nsix";
  for detail in [Detail::Overview, Detail::Details] {
    for streaming in [true, false] {
      assert_eq!(
        render(&assistant(streaming, thinking), detail),
        ["", "   + thinking: one"],
        "{detail:?} streaming={streaming}"
      );
    }
  }
}

/// `all` -- the explicit show-everything toggle -- opens the block:
/// its paragraphs behind the bar, live and settled alike.
#[test]
fn all_opens_the_thinking_block() {
  let thinking = "one\n\ntwo";
  for streaming in [true, false] {
    assert_eq!(
      render(&assistant(streaming, thinking), Detail::All),
      ["", "   - thinking", "   | one", "   | two"],
      "streaming={streaming}"
    );
  }
}

/// The summary is the first sentence of the first paragraph, not the
/// whole paragraph.
#[test]
fn the_summary_stops_at_the_first_sentence() {
  let thinking = "Plan the edit. Then run it.\n\nAnd report.";
  assert_eq!(
    render(&assistant(false, thinking), Detail::Overview),
    ["", "   + thinking: Plan the edit."]
  );
}

/// A first sentence past the column cap is cut with the ellipsis, so
/// the row never wraps however wide the terminal.
#[test]
fn a_long_summary_stops_at_the_column_cap() {
  let thinking = format!("{} tail.", "word ".repeat(60));
  let rows = render(&assistant(false, &thinking), Detail::Overview);
  assert_eq!(rows.len(), 2);
  let summary = &rows[1];
  assert!(summary.ends_with("..."), "{summary}");
  assert!(
    crate::width::str_width(summary) <= crate::rows::THINKING_SUMMARY_MAX + "   + thinking: ".len(),
    "{summary}"
  );
}

/// The summary row is the same for a streaming and a settled block.
#[test]
fn the_summary_row_ignores_streaming() {
  let thinking = "Plan the edit\n\nthen run it";
  assert_eq!(
    render(&assistant(true, thinking), Detail::Overview),
    render(&assistant(false, thinking), Detail::Overview),
  );
}
