use crate::info_commands::grouped;
use crate::theme::{Theme, ThemeColor};
use crate::width::{truncate_line, wrap_text};
use crate::{Line, Span};

pub use eukhe_types::daemon::CompactionReason;

fn loader_label(reason: CompactionReason, focus: Option<&str>, cancel_hint: &str) -> String {
  let focus = focus.map_or_default(|focus| format!(" (focus: {focus})"));
  let label = match reason {
    CompactionReason::Manual => format!("Compacting context{focus}..."),
    CompactionReason::Overflow => "Context overflow detected, Auto-compacting...".to_string(),
    CompactionReason::Threshold => "Auto-compacting...".to_string(),
  };
  format!("{label} ({cancel_hint} to cancel)")
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompactionState {
  pub reason: CompactionReason,
  pub custom_instructions: Option<String>,
  pub summary: String,
}

#[must_use]
pub fn render_compaction_loader(
  state: &CompactionState,
  turn_elapsed_secs: u64,
  frame: usize,
  cancel_hint: &str,
  theme: &Theme,
  width: usize,
) -> Vec<Line> {
  let muted = theme.fg_style(ThemeColor::Muted);
  let spinner = crate::glyphs::SPINNER[frame % crate::glyphs::SPINNER.len()];
  let focus = state
    .custom_instructions
    .as_deref()
    .filter(|instructions| !instructions.is_empty())
    .map(|instructions| {
      let truncated = truncate_line(
        &vec![Span::raw(instructions.to_string())],
        60,
        crate::glyphs::ELLIPSIS,
      );
      truncated
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
    });
  let label = format!(
    "{}{}{}",
    loader_label(state.reason, focus.as_deref(), cancel_hint),
    crate::glyphs::SEP,
    crate::chat::format_working_elapsed(turn_elapsed_secs)
  );
  let mut row: Line = vec![Span::styled(
    " ".to_string(),
    crate::style::Style::default(),
  )];
  row.push(Span::styled(spinner.to_string(), muted));
  row.push(Span::raw(" ".to_string()));
  row.push(Span::styled(label, muted));
  vec![
    Vec::new(),
    crate::chat::pad_to(row, width, crate::style::Style::default()),
  ]
}

pub const STREAM_BLOCK_MAX_ROWS: usize = 8;

pub fn render_compaction_stream(
  state: &CompactionState,
  expanded: bool,
  theme: &Theme,
  width: usize,
) -> Vec<Line> {
  if !expanded || state.summary.trim().is_empty() {
    return Vec::new();
  }
  let body = theme.fg_style(ThemeColor::RefinementSummary);
  let content_width = crate::branch::branch_content_width(width);
  let window = (STREAM_BLOCK_MAX_ROWS + 1) * (content_width + 1);
  let total_chars = state.summary.chars().count();
  let clamped = total_chars > window;
  let text = if clamped {
    state
      .summary
      .chars()
      .skip(total_chars - window)
      .collect::<String>()
  } else {
    state.summary.clone()
  };
  let wrapped = crate::width::wrap_text(&text, content_width);
  let truncated = clamped || wrapped.len() > STREAM_BLOCK_MAX_ROWS;
  let rows_to_paint = wrapped.len().saturating_sub(STREAM_BLOCK_MAX_ROWS)..;
  let mut painted: Vec<Line> = Vec::new();
  for (offset, line) in wrapped[rows_to_paint].iter().enumerate() {
    let mut row: Line = Vec::new();
    if truncated && offset == 0 {
      row.push(Span::styled(
        format!("{} ", crate::glyphs::ELLIPSIS),
        theme.fg_style(ThemeColor::Dim),
      ));
      row.extend(crate::width::slice_line_by_column(
        &line
          .iter()
          .map(|span| Span::styled(span.content.clone(), body))
          .collect::<Line>(),
        0,
        content_width.saturating_sub(2),
      ));
    } else {
      row.extend(
        line
          .iter()
          .map(|span| Span::styled(span.content.clone(), body)),
      );
    }
    painted.push(row);
  }
  crate::branch::branch_rows(painted, theme)
    .into_iter()
    .map(|row| {
      let row = crate::width::truncate_line(&row, width, "");
      crate::chat::pad_to(row, width, crate::style::Style::default())
    })
    .collect()
}

#[must_use]
pub fn render_compaction_summary(
  summary: &str,
  tokens_before: u64,
  custom_instructions: Option<&str>,
  expanded: bool,
  theme: &Theme,
  width: usize,
) -> Vec<Line> {
  let header = theme.fg_style(ThemeColor::RefinementHeader);
  let body = theme.fg_style(ThemeColor::RefinementSummary);
  let dim = theme.fg_style(ThemeColor::Dim);
  let summary = if summary.trim().is_empty() {
    "No summary was recorded for this compaction."
  } else {
    summary
  };
  let focus = custom_instructions
    .filter(|instructions| !instructions.is_empty())
    .map_or_default(|instructions| format!(" - focus: {instructions}"));
  let mut line: Line = vec![Span::styled(
    format!("{} Context compacted", crate::glyphs::NOTICE),
    header,
  )];
  if expanded {
    line.push(Span::styled(
      format!(" - Compacted from {} tokens{focus}", grouped(tokens_before)),
      dim,
    ));
  }
  let mut rows = crate::custom_message::render::text_rows(&line, width);
  if !expanded {
    let collapsed = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    rows.extend(collapsed_summary_rows(&collapsed, body, width));
    return rows;
  }
  let mut md = crate::markdown::MarkdownStyle::from_theme(theme);
  md.body = body;
  rows.extend(crate::branch::branch_markdown(summary, &md, theme, width));
  rows
}

fn collapsed_summary_rows(summary: &str, style: crate::style::Style, width: usize) -> Vec<Line> {
  let content_width = width.saturating_sub(1).max(1);
  let wrapped = wrap_text(summary, content_width);
  let mut lines: Vec<String> = wrapped
    .iter()
    .map(|line| {
      line
        .iter()
        .map(|span| span.content.as_str())
        .collect::<String>()
    })
    .collect();
  if lines.len() > 2 {
    lines.truncate(2);
    let second = vec![Span::raw(format!(
      "{} {}",
      lines[1],
      crate::glyphs::ELLIPSIS
    ))];
    let truncated = truncate_line(&second, content_width, crate::glyphs::ELLIPSIS);
    lines[1] = truncated
      .iter()
      .map(|span| span.content.as_str())
      .collect::<String>();
  }
  lines
    .into_iter()
    .map(|line| {
      crate::chat::pad_to(
        vec![Span::styled(format!(" {line}"), style)],
        width,
        crate::style::Style::default(),
      )
    })
    .collect()
}

#[cfg(test)]
mod tests {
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

  #[test]
  fn stream_block_renders_expanded_only_on_the_branch_grammar() {
    let state = streamed_state(
      CompactionReason::Threshold,
      "Summary line one.\nSecond line.",
    );
    assert_eq!(
      render_compaction_stream(&state, false, &theme(), 80).len(),
      0
    );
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

  #[test]
  fn stream_block_marks_the_cut_even_when_the_clamped_suffix_is_few_rows() {
    let mut summary = String::new();
    for _ in 0..400 {
      summary.push('x');
      summary.push('\u{0301}');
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

  #[test]
  fn summary_row_expanded_metadata() {
    let rows =
      render_compaction_summary("the story so far", 1234, Some("tests"), true, &theme(), 80);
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
}
