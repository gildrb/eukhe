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
#[path = "compaction_row_tests.rs"]
mod tests;
