use crate::{Line, Span};

pub(crate) const BRANCH_GUTTER: &str = crate::render::glyphs::BRANCH;

pub(crate) const BRANCH_CONTINUATION: &str = "   ";

pub(crate) const BRANCH_INDENT: &str = "    ";

pub(crate) fn branch_content_width(width: usize) -> usize {
  width.saturating_sub(4).max(1)
}

pub(crate) fn branch_rows(lines: Vec<Line>, theme: &crate::preferences::theme::Theme) -> Vec<Line> {
  let dim = theme.fg_style(crate::preferences::theme::ThemeColor::Dim);
  let mut first_content = true;
  lines
    .into_iter()
    .map(|mut line| {
      let use_gutter = first_content && line.iter().any(|span| !span.content.trim().is_empty());
      if use_gutter {
        first_content = false;
      }
      let mut row: Line = vec![Span::raw(" ")];
      if use_gutter {
        row.push(Span::styled(BRANCH_GUTTER.to_string(), dim));
      } else {
        row.push(Span::raw(BRANCH_CONTINUATION.to_string()));
      }
      row.append(&mut line);
      row
    })
    .collect()
}

pub(crate) fn split_line_on_newlines(line: &Line) -> Vec<Line> {
  let mut rows: Vec<Line> = Vec::new();
  let mut current: Line = Vec::new();
  for span in line {
    let mut pieces = span.content.as_str().split('\n');
    let first = pieces.next().unwrap_or_default();
    current.push(Span::styled(first.to_string(), span.style));
    for piece in pieces {
      rows.push(std::mem::take(&mut current));
      current.push(Span::styled(piece.to_string(), span.style));
    }
  }
  rows.push(current);
  rows
}

pub(crate) fn branch_block(
  line: &Line,
  theme: &crate::preferences::theme::Theme,
  width: usize,
) -> Vec<Line> {
  let flat: String = line.iter().map(|span| span.content.as_str()).collect();
  if flat.trim().is_empty() {
    return Vec::new();
  }
  let content_width = branch_content_width(width);
  let mut wrapped: Vec<Line> = Vec::new();
  for source in split_line_on_newlines(line) {
    wrapped.extend(crate::render::width::wrap_line(&source, content_width));
  }
  branch_rows(wrapped, theme)
    .into_iter()
    .map(|row| crate::render::width::truncate_line(&row, width, ""))
    .collect()
}

pub(crate) fn branch_markdown(
  text: &str,
  style: &crate::render::markdown::MarkdownStyle,
  theme: &crate::preferences::theme::Theme,
  width: usize,
) -> Vec<Line> {
  branch_rows(
    crate::render::markdown::render_markdown(text, branch_content_width(width), style),
    theme,
  )
  .into_iter()
  .map(|row| crate::render::width::truncate_line(&row, width, ""))
  .collect()
}

#[cfg(test)]
mod tests;
