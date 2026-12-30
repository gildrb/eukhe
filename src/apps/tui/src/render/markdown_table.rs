use crate::render::glyphs::{TABLE_CROSS, TABLE_H, TABLE_V};
use crate::render::markdown::{render_inline, wrap_spans, MarkdownStyle};
use crate::render::style::Style;
use crate::render::width::{line_width, str_width};
use crate::{Line, Span};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Table {
  pub header: Vec<String>,
  pub rows: Vec<Vec<String>>,
  pub raw: Vec<String>,
}

fn split_cells(row: &str, expected: Option<usize>) -> Vec<String> {
  let mut escaped = false;
  let mut cells: Vec<String> = row
    .split(|ch| {
      let separator = ch == '|' && !escaped;
      escaped = ch == '\\' && !escaped;
      separator
    })
    .map(|cell| cell.trim().replace("\\|", "|"))
    .collect();
  if cells.len() > 1 && cells[0].trim().is_empty() {
    cells.remove(0);
  }
  if matches!(cells.last(), Some(last) if last.trim().is_empty()) && cells.len() > 1 {
    cells.pop();
  }
  if let Some(expected) = expected {
    cells.resize_with(expected, String::new);
  }
  cells
}

fn delimiter_columns(line: &str) -> Option<usize> {
  let trimmed = line.trim();
  if !trimmed.contains(['|', ':']) {
    return None;
  }
  let body = trimmed.strip_prefix('|').unwrap_or(trimmed);
  let body = body.strip_suffix('|').unwrap_or(body);
  let cells: Vec<&str> = body.split('|').collect();
  let valid = cells.iter().all(|cell| {
    let cell = cell.trim();
    let dashes = cell.trim_matches(':');
    !dashes.is_empty() && dashes.chars().all(|c| c == '-')
  });
  valid.then_some(cells.len())
}

pub(crate) fn is_table_start(header_line: &str, next_line: Option<&&str>) -> bool {
  next_line
    .and_then(|line| delimiter_columns(line))
    .is_some_and(|cols| split_cells(header_line, None).len() == cols)
}

fn ends_table(line: &str) -> bool {
  let trimmed = line.trim();
  if trimmed.is_empty() {
    return true;
  }
  let heading = trimmed.starts_with('#')
    && (trimmed.len() == 1 || trimmed[1..].starts_with(char::is_whitespace));
  trimmed.starts_with("```")
    || heading
    || trimmed.starts_with('>')
    || crate::render::markdown::is_hr(trimmed)
    || crate::render::markdown::list_marker(trimmed).is_some()
}

pub(crate) fn parse_table_block(lines: &[&str], index: &mut usize) -> Table {
  let header = split_cells(lines[*index], None);
  let num_cols = header.len();
  let mut raw = vec![lines[*index].to_string(), lines[*index + 1].to_string()];
  *index += 2;
  let mut rows: Vec<Vec<String>> = Vec::new();
  while *index < lines.len() && !ends_table(lines[*index]) {
    rows.push(split_cells(lines[*index], Some(num_cols)));
    raw.push(lines[*index].to_string());
    *index += 1;
  }
  Table { header, rows, raw }
}

struct TableLayout {
  rows: Vec<Vec<Line>>,
  column_widths: Vec<usize>,
}

fn table_layout(
  header: &[String],
  rows: &[Vec<String>],
  width: usize,
  style: &MarkdownStyle,
) -> Option<TableLayout> {
  let num_cols = header.len();
  let border_overhead = 3 * num_cols + 1;
  let available_for_cells = width.saturating_sub(border_overhead);
  if num_cols == 0 || available_for_cells < num_cols {
    return None;
  }
  let max_unbroken_word_width = 30usize;

  let rows: Vec<Vec<Line>> = std::iter::once(header)
    .chain(rows.iter().map(Vec::as_slice))
    .map(|row| row.iter().map(|cell| render_inline(cell, style)).collect())
    .collect();
  let mut natural = vec![0; num_cols];
  let mut min_word = vec![1; num_cols];
  for row in &rows {
    for (col, spans) in row.iter().enumerate() {
      natural[col] = natural[col].max(line_width(spans));
      min_word[col] = min_word[col].max(longest_word_width(spans, max_unbroken_word_width));
    }
  }

  let mut column_widths = if min_word.iter().sum::<usize>() > available_for_cells {
    let mut widths = vec![1; num_cols];
    let leftover = grow_columns(&mut widths, &min_word, available_for_cells);
    for width in widths.iter_mut().take(leftover) {
      *width += 1;
    }
    widths
  } else {
    min_word
  };
  if natural.iter().sum::<usize>() <= available_for_cells {
    for (width, natural) in column_widths.iter_mut().zip(natural) {
      *width = (*width).max(natural);
    }
  } else {
    let remaining = grow_columns(&mut column_widths, &natural, available_for_cells);
    for (width, _) in column_widths
      .iter_mut()
      .zip(natural)
      .filter(|(width, natural)| **width < *natural)
      .take(remaining)
    {
      *width += 1;
    }
  }

  Some(TableLayout {
    rows,
    column_widths,
  })
}

fn grow_columns(widths: &mut [usize], target: &[usize], available: usize) -> usize {
  let extra = available - widths.iter().sum::<usize>();
  let potential: usize = target
    .iter()
    .zip(widths.iter())
    .map(|(target, width)| target.saturating_sub(*width))
    .sum();
  let mut remaining = extra;
  for (width, target) in widths.iter_mut().zip(target) {
    let growth = target.saturating_sub(*width) * extra / potential;
    *width += growth;
    remaining -= growth;
  }
  remaining
}

pub(crate) fn render_table(
  header: &[String],
  rows: &[Vec<String>],
  raw: &[String],
  width: usize,
  style: &MarkdownStyle,
  out: &mut Vec<Line>,
) {
  if header.is_empty() {
    return;
  }
  let Some(TableLayout {
    rows,
    column_widths,
  }) = table_layout(header, rows, width, style)
  else {
    for raw_line in raw {
      wrap_spans(&[Span::raw(raw_line.clone())], width, Style::default(), out);
    }
    return;
  };

  let inner: Vec<String> = column_widths
    .iter()
    .map(|&w| TABLE_H.repeat(w + 2))
    .collect();
  let border = format!("{TABLE_CROSS}{}{TABLE_CROSS}", inner.join(TABLE_CROSS));
  let cell_open = format!("{TABLE_V} ");
  let cell_sep = format!(" {TABLE_V} ");
  let cell_close = format!(" {TABLE_V}");
  out.push(vec![Span::raw(border.clone())]);

  let header_only = rows.len() == 1;
  for row in rows {
    let mut cells: Vec<_> = row
      .iter()
      .zip(&column_widths)
      .map(|(spans, &width)| wrap_cell(spans, width).into_iter())
      .collect();
    let row_lines = cells.iter().map(ExactSizeIterator::len).max().unwrap_or(0);
    for _ in 0..row_lines {
      let mut row_line: Line = vec![Span::raw(cell_open.clone())];
      for (col, cell) in cells.iter_mut().enumerate() {
        if col > 0 {
          row_line.push(Span::raw(cell_sep.clone()));
        }
        let text = cell.next().unwrap_or_default();
        let pad = column_widths[col].saturating_sub(line_width(&text));
        row_line.extend(text);
        if pad > 0 {
          row_line.push(Span::raw(" ".repeat(pad)));
        }
      }
      row_line.push(Span::raw(cell_close.clone()));
      out.push(row_line);
    }
    out.push(vec![Span::raw(border.clone())]);
  }
  if header_only {
    out.push(vec![Span::raw(border)]);
  }
}

fn wrap_cell(spans: &Line, width: usize) -> Vec<Line> {
  let mut wrapped: Vec<Line> = Vec::new();
  wrap_spans(spans, width.max(1), Style::default(), &mut wrapped);
  wrapped
}

fn longest_word_width(spans: &Line, max_width: usize) -> usize {
  let text: String = spans.iter().map(|s| s.content.as_str()).collect();
  let mut longest = 0usize;
  for word in text.split_whitespace() {
    longest = longest.max(str_width(word));
  }
  longest.min(max_width).max(1)
}

#[cfg(test)]
mod tests;
