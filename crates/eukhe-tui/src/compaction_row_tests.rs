use super::*;
use crate::theme::{ColorMode, Theme};
use crate::width::str_width;

fn theme() -> Theme {
  Theme::builtin("forge", ColorMode::TrueColor)
}

fn plain(rows: &[Line]) -> Vec<String> {
  rows
    .iter()
    .map(|line| {
      line
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
    })
    .map(|row| row.trim_end().to_string())
    .collect()
}

/// The label of one rendered loader row (spinner, margin, then the
/// message text).
fn loader_text(state: &CompactionState, cancel_hint: &str) -> String {
  let rows = render_compaction_loader(state, 0, 0, cancel_hint, &theme(), 80);
  plain(&rows)[1].trim().to_string()
}

fn state(reason: CompactionReason, custom_instructions: Option<String>) -> CompactionState {
  CompactionState {
    reason,
    custom_instructions,
    summary: String::new(),
  }
}

fn streamed_state(reason: CompactionReason, summary: &str) -> CompactionState {
  CompactionState {
    reason,
    custom_instructions: None,
    summary: summary.to_string(),
  }
}

#[test]
fn loader_label_matches_ts() {
  assert_eq!(
    loader_text(
      &state(
        CompactionReason::Manual,
        Some("focus on the goal".to_string())
      ),
      "Ctrl+C"
    ),
    "| Compacting context (focus: focus on the goal)... (Ctrl+C to cancel) - 0s"
  );
  assert_eq!(
    loader_text(&state(CompactionReason::Manual, None), "Ctrl+C"),
    "| Compacting context... (Ctrl+C to cancel) - 0s"
  );
  assert_eq!(
    loader_text(&state(CompactionReason::Overflow, None), "Ctrl+C"),
    "| Context overflow detected, Auto-compacting... (Ctrl+C to cancel) - 0s"
  );
  assert_eq!(
    loader_text(&state(CompactionReason::Threshold, None), "Ctrl+C"),
    "| Auto-compacting... (Ctrl+C to cancel) - 0s"
  );
}

/// The live streamed block renders only in the expanded detail
/// (`all`): collapsed details keep the loader alone (TS geometry),
/// and the expanded block nests on the branch grammar -- the gutter
/// on the first content row hanging off the loader, the four-column
/// continuation indent on every row after -- exactly like the
/// expanded `* Context compacted` content that settles it.
#[test]
fn stream_block_renders_expanded_only_on_the_branch_grammar() {
  let state = streamed_state(
    CompactionReason::Threshold,
    "Summary line one.\nSecond line.",
  );
  // Collapsed details: nothing (the loader stands alone).
  assert_eq!(
    render_compaction_stream(&state, false, &theme(), 80).len(),
    0
  );
  // An empty live summary: nothing yet (no delta arrived).
  let empty = CompactionState {
    reason: CompactionReason::Threshold,
    custom_instructions: None,
    summary: String::new(),
  };
  assert_eq!(
    render_compaction_stream(&empty, true, &theme(), 80).len(),
    0
  );

  let rows = render_compaction_stream(&state, true, &theme(), 80);
  let text = plain(&rows);
  assert_eq!(text.len(), 2, "one wrapped row per summary line: {text:?}");
  assert!(
    text[0].starts_with(&format!(" {}", crate::branch::BRANCH_GUTTER)),
    "the first content row hangs off the loader on the branch gutter: {text:?}"
  );
  assert!(text[0].contains("Summary line one."));
  assert!(
    text[1].starts_with(crate::branch::BRANCH_INDENT),
    "continuation rows sit on the branch indent: {text:?}"
  );
  assert!(text[1].contains("Second line."));
}

/// The live block follows the generation: a summary longer than the
/// cap renders its newest wrapped rows (a scrolling tail), with a
/// dim ellipsis marking the cut -- the status area never outgrows
/// [`STREAM_BLOCK_MAX_ROWS`].
#[test]
fn stream_block_follows_the_generation_tail() {
  let summary: String = (0..40)
    .map(|index| format!("generated line {index}."))
    .collect::<Vec<_>>()
    .join("\n");
  let state = streamed_state(CompactionReason::Threshold, &summary);
  let rows = render_compaction_stream(&state, true, &theme(), 80);
  assert_eq!(rows.len(), STREAM_BLOCK_MAX_ROWS);
  let text = plain(&rows);
  assert!(
    text[0].starts_with(&format!(" {}...", crate::branch::BRANCH_GUTTER))
      || text[0].contains("..."),
    "the cut tail is marked: {text:?}"
  );
  // The tail shows the NEWEST rows: the last rendered row carries
  // the summary's final line.
  assert!(
    text
      .last()
      .is_some_and(|row| row.contains("generated line 39.")),
    "the block follows the generation: {text:?}"
  );
  assert!(
    !text.iter().any(|row| row.contains("generated line 0.")),
    "the oldest rows scrolled out of the cap: {text:?}"
  );
}

/// The ellipsis marks dropped CONTENT, not the kept row count: a
/// combining-mark-heavy summary (zero-width scalars ride every row,
/// so the scalar window holds more display rows than usual) can
/// clamp yet wrap to fewer rows than the cap -- the cut still shows
/// its marker (Macroscope round 3).
#[test]
fn stream_block_marks_the_cut_even_when_the_clamped_suffix_is_few_rows() {
  let mut summary = String::new();
  for _ in 0..400 {
    summary.push('x');
    summary.push('\u{0301}'); // combining acute accent
  }
  let state = streamed_state(CompactionReason::Threshold, &summary);
  let rows = render_compaction_stream(&state, true, &theme(), 80);
  let text = plain(&rows);
  assert!(
    text.first().is_some_and(|row| row.contains("...")),
    "the clamped cut shows its ellipsis: {text:?}"
  );
  assert!(
    rows.len() <= STREAM_BLOCK_MAX_ROWS,
    "the cap bounds the block: {text:?}"
  );
  // And a SHORT combining-mark summary (inside the window, at most
  // a few rows) stays unmarked -- nothing was dropped.
  let mut short = String::new();
  for _ in 0..20 {
    short.push('x');
    short.push('\u{0301}');
  }
  let state = streamed_state(CompactionReason::Threshold, &short);
  let rows = render_compaction_stream(&state, true, &theme(), 80);
  let text = plain(&rows);
  assert!(
    !text.iter().any(|row| row.contains("...")),
    "nothing was dropped, no marker: {text:?}"
  );
}

#[test]
fn loader_label_truncates_long_focus() {
  let long = "x".repeat(80);
  let label = loader_text(&state(CompactionReason::Manual, Some(long)), "Ctrl+C");
  assert!(
    label.contains(&format!("(focus: {}...)", "x".repeat(57))),
    "{label}"
  );
}

#[test]
fn loader_rows_match_ts_geometry() {
  let state = CompactionState {
    reason: CompactionReason::Manual,
    custom_instructions: None,
    summary: String::new(),
  };
  let rows = render_compaction_loader(&state, 0, 0, "Ctrl+C", &theme(), 80);
  assert_eq!(rows.len(), 2, "TS Loader renders a blank then the row");
  let text = plain(&rows);
  assert!(text[1].contains("Compacting context... (Ctrl+C to cancel)"));
  // One margin column, then the spinner (the working loader's row
  // geometry), all muted.
  assert!(text[1].starts_with(&format!(" {}", crate::glyphs::SPINNER[0])));
}

#[test]
fn summary_row_collapsed_shape() {
  let rows = render_compaction_summary(
    "The session covered:\n  - task one\n  - task two",
    12345,
    None,
    false,
    &theme(),
    60,
  );
  let text = plain(&rows);
  assert_eq!(text[0].trim(), "* Context compacted");
  // Whitespace collapsed, one leading inset column, capped at 2 lines.
  assert_eq!(text[1].trim(), "The session covered: - task one - task two");
  assert_eq!(text.len(), 2, "a short summary renders no third line");
}

#[test]
fn summary_row_truncates_long_summaries() {
  let summary = (0..40)
    .map(|i| format!("word{i}"))
    .collect::<Vec<_>>()
    .join(" ");
  let rows = render_compaction_summary(&summary, 100, None, false, &theme(), 40);
  let text = plain(&rows);
  assert_eq!(text.len(), 3, "header + two summary lines");
  assert!(
    text[2].ends_with("..."),
    "the second line carries the ellipsis: {:?}",
    text[2]
  );
}

#[test]
fn summary_row_empty_summary_falls_back() {
  let rows = render_compaction_summary("", 100, None, false, &theme(), 60);
  let text = plain(&rows);
  assert_eq!(
    text[1].trim(),
    "No summary was recorded for this compaction."
  );
}

/// The expanded metadata rides the header row (TS #2779): the dim
/// ` - Compacted from N tokens - focus: ...` span after the header span.
#[test]
fn summary_row_expanded_metadata() {
  let rows = render_compaction_summary("the story so far", 1234, Some("tests"), true, &theme(), 80);
  let header = "* Context compacted";
  let meta = " - Compacted from 1,234 tokens - focus: tests";
  let used = 1 + str_width(header) + str_width(meta);
  assert_eq!(
    rows[0],
    vec![
      Span::raw(" "),
      Span::styled(header, theme().fg_style(ThemeColor::RefinementHeader)),
      Span::styled(meta, theme().fg_style(ThemeColor::Dim)),
      Span::raw(" ".repeat(80 - used)),
    ],
    "{rows:?}"
  );
}

/// The expanded body hangs on the branch grammar: the first markdown
/// row carries the dim branch (`BRANCH`) gutter hanging off the
/// `*` header (with its metadata), every row after the matching
/// indent -- and nothing else below the body.
#[test]
fn summary_row_expanded_renders_markdown_body() {
  let rows = render_compaction_summary(
    "## Summary\nthe session story",
    100,
    None,
    true,
    &theme(),
    60,
  );
  let text = plain(&rows);
  assert_eq!(
    text,
    vec![
      " * Context compacted - Compacted from 100 tokens",
      format!(" {}Summary", crate::branch::BRANCH_GUTTER).as_str(),
      "",
      format!("{}the session story", crate::branch::BRANCH_INDENT).as_str(),
    ],
    "no extra rows: {text:?}"
  );
  assert_eq!(rows[1][1].style, theme().fg_style(ThemeColor::Dim));
  assert_eq!(rows[3][0].style, crate::style::Style::default());
}

#[test]
fn digits_group_with_commas() {
  assert_eq!(grouped(0), "0");
  assert_eq!(grouped(999), "999");
  assert_eq!(grouped(1234), "1,234");
  assert_eq!(grouped(12_345_678), "12,345,678");
}
