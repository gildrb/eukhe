use unicode_segmentation::UnicodeSegmentation;

use crate::render::style::Style;
use crate::{Line, Span};

const HEAD: &str = "\x1b]eukhe;wrap-head\x07";
const CONTINUATION: &str = "\x1b]eukhe;wrap-next\x07";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowWrap {
  Single,
  Head,
  Continuation,
}

pub(crate) fn rows(indent: &str, text: &str, style: Style, width: usize) -> Vec<Line> {
  let width = width.max(1);
  let mut clipped = String::new();
  let mut used = 0usize;
  for grapheme in indent.graphemes(true) {
    let cells = crate::render::width::grapheme_width(grapheme);
    if used + cells > width {
      break;
    }
    clipped.push_str(grapheme);
    used += cells;
  }
  let mut pieces: Vec<String> = Vec::new();
  let mut piece = String::new();
  for grapheme in text.graphemes(true) {
    let cells = crate::render::width::grapheme_width(grapheme);
    if cells > width {
      continue;
    }
    if used + cells > width && used > 0 {
      pieces.push(std::mem::take(&mut piece));
      used = 0;
    }
    piece.push_str(grapheme);
    used += cells;
  }
  pieces.push(piece);
  let open = crate::render::hyperlinks::osc8_open(text);
  let styled = |piece: String| {
    Span::styled(
      format!("{open}{piece}{}", crate::render::hyperlinks::OSC8_CLOSE),
      style,
    )
  };
  let single = pieces.len() == 1;
  pieces
    .into_iter()
    .enumerate()
    .map(|(index, piece)| match (index, single) {
      (0, true) => vec![Span::raw(clipped.clone()), styled(piece)],
      (0, false) => vec![Span::raw(HEAD), Span::raw(clipped.clone()), styled(piece)],
      (_, _) => vec![Span::raw(CONTINUATION), styled(piece)],
    })
    .collect()
}

pub(crate) fn row_wrap(row: &[Span]) -> RowWrap {
  match row.first().map(|span| span.content.as_str()) {
    Some(HEAD) => RowWrap::Head,
    Some(CONTINUATION) => RowWrap::Continuation,
    Some(_) | None => RowWrap::Single,
  }
}

pub(crate) fn content(row: &[Span]) -> &[Span] {
  match row_wrap(row) {
    RowWrap::Single => row,
    RowWrap::Head | RowWrap::Continuation => &row[1..],
  }
}

#[cfg(test)]
pub(crate) fn logical_lines(rows: &[Line]) -> Vec<String> {
  let mut lines: Vec<String> = Vec::new();
  for row in rows {
    let text = crate::interaction::app::plain_row(row);
    match (row_wrap(row), lines.last_mut()) {
      (RowWrap::Continuation, Some(last)) => last.push_str(&text),
      (RowWrap::Continuation | RowWrap::Single | RowWrap::Head, _) => lines.push(text),
    }
  }
  lines
}

#[cfg(test)]
mod tests;
