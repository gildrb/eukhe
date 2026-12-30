use crate::preferences::theme::{Theme, ThemeBg, ThemeColor};
use crate::render::rows::Gutter;
use crate::{Line, Span};

#[must_use]
pub fn render_slash_command(text: &str, theme: &Theme, width: usize) -> Vec<Line> {
  let gutter = Gutter::User;
  let bg = theme.bg_style(ThemeBg::UserMessageBg);
  let mut mark = Some(Span::styled(
    crate::render::glyphs::MARK_USER,
    bg.patch(theme.fg_style(ThemeColor::Accent)),
  ));
  let mut lines: Vec<Line> = source_paragraphs(text, theme)
    .iter()
    .flat_map(|paragraph| crate::render::width::wrap_line(paragraph, gutter.body_width(width)))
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
      crate::transcript::chat::pad_to(row, width, bg)
    })
    .collect();
  crate::terminal::osc133::mark_message(&mut rows);
  rows
}

fn source_paragraphs(text: &str, theme: &Theme) -> Vec<Line> {
  let mut styled: Line = Vec::new();
  let mut offset = 0usize;
  for span in crate::input::prompt_highlight::slash_command_source_spans(text) {
    if span.start > offset {
      styled.push(Span::raw(crate::input::prompt_highlight::char_slice(
        text, offset, span.start,
      )));
    }
    styled.push(theme.fg(
      span.color,
      crate::input::prompt_highlight::char_slice(text, span.start, span.end),
    ));
    offset = span.end;
  }
  let total = text.chars().count();
  if offset < total {
    styled.push(Span::raw(crate::input::prompt_highlight::char_slice(
      text, offset, total,
    )));
  }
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
