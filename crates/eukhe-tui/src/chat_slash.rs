use crate::rows::Gutter;
use crate::theme::{Theme, ThemeBg, ThemeColor};
use crate::{Line, Span};

/// The command echo row: the full typed command, laid out like a user
/// message. TS `styleSlashCommandText` + `Text`: the `/name` command
/// segment renders in `accent` (the whole text when the row is not a slash
/// command); `@path` and `--flag` argument tokens highlight in `success`
/// and `mdLink`, a bare `--` separator only for argument-taking commands;
/// the styled text then wraps, so a token split by a line break keeps its
/// color on both halves. Every span carries the band: a fg-only styled
/// token must not open a transparent gap in it.
#[must_use]
pub fn render_slash_command(text: &str, theme: &Theme, width: usize) -> Vec<Line> {
  let gutter = Gutter::User;
  let bg = theme.bg_style(ThemeBg::UserMessageBg);
  let mut mark = Some(Span::styled(
    crate::glyphs::MARK_USER,
    bg.patch(theme.fg_style(ThemeColor::Accent)),
  ));
  let mut lines: Vec<Line> = source_paragraphs(text, theme)
    .iter()
    .flat_map(|paragraph| crate::width::wrap_line(paragraph, gutter.body_width(width)))
    .collect();
  if lines.is_empty() {
    lines.push(Vec::new());
  }
  let mut rows: Vec<Line> = lines
    .into_iter()
    .map(|line| {
      let row: Line = if let Some(mark) = mark.take() {
        gutter.lead(Some(mark), theme)
      } else {
        gutter.hang(theme)
      }
      .into_iter()
      .chain(line)
      .map(|span| Span::styled(span.content, bg.patch(span.style)))
      .collect();
      crate::chat::pad_to(row, width, bg)
    })
    .collect();
  // Zone markers on the echo block (TS `SlashCommandMessageComponent`);
  // result rows render unmarked.
  crate::osc133::mark_message(&mut rows);
  rows
}

/// Styled source paragraphs shared by rendering and exact row measurement.
fn source_paragraphs(text: &str, theme: &Theme) -> Vec<Line> {
  // The styled source line: the accent and token spans over the typed
  // text (default foreground between them, TS `styleOther` identity).
  let mut styled: Line = Vec::new();
  let mut offset = 0usize;
  for span in crate::prompt_highlight::slash_command_source_spans(text) {
    if span.start > offset {
      styled.push(Span::raw(crate::prompt_highlight::char_slice(
        text, offset, span.start,
      )));
    }
    styled.push(theme.fg(
      span.color,
      crate::prompt_highlight::char_slice(text, span.start, span.end),
    ));
    offset = span.end;
  }
  let total = text.chars().count();
  if offset < total {
    styled.push(Span::raw(crate::prompt_highlight::char_slice(
      text, offset, total,
    )));
  }
  // Wrap the styled line (TS wraps the styled string), splitting on the
  // source newlines like `wrapTextWithAnsi` splits input lines.
  let mut paragraphs: Vec<Line> = vec![Vec::new()];
  for span in &styled {
    for (index, part) in span.content.split('\n').enumerate() {
      if index > 0 {
        paragraphs.push(Vec::new());
      }
      if !part.is_empty() {
        paragraphs
          .last_mut()
          .expect("paragraph list starts non-empty")
          .push(Span::styled(part, span.style));
      }
    }
  }
  paragraphs
}

#[cfg(test)]
#[path = "chat_slash_tests.rs"]
mod tests;
