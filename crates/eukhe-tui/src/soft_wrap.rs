use unicode_segmentation::UnicodeSegmentation;

use crate::style::Style;
use crate::{Line, Span};

/// Marks the first row of a block. A private OSC string: zero-width for
/// every width measurement, and never written to the terminal.
const HEAD: &str = "\x1b]eukhe;wrap-head\x07";
/// Marks every later row of a block.
const CONTINUATION: &str = "\x1b]eukhe;wrap-next\x07";

/// How a row sits in a soft-wrapped block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowWrap {
  /// A row of its own.
  Single,
  /// The first row of a block.
  Head,
  /// A row that continues the row above it.
  Continuation,
}

/// Lay `text` (plain, control-free) out as a block at `width`: `indent`
/// unstyled, then the text in `style`, each row's piece an OSC 8
/// hyperlink to the whole text. Each row is filled the way the
/// terminal's autowrap fills it -- to the last column, or one short when
/// a wide grapheme would straddle the edge -- so the rows the terminal
/// shows are exactly the rows returned. Text that fits one row is a
/// single row.
pub(crate) fn rows(indent: &str, text: &str, style: Style, width: usize) -> Vec<Line> {
  let width = width.max(1);
  let mut clipped = String::new();
  let mut used = 0usize;
  for grapheme in indent.graphemes(true) {
    let cells = crate::width::grapheme_width(grapheme);
    if used + cells > width {
      break;
    }
    clipped.push_str(grapheme);
    used += cells;
  }
  let mut pieces: Vec<String> = Vec::new();
  let mut piece = String::new();
  for grapheme in text.graphemes(true) {
    let cells = crate::width::grapheme_width(grapheme);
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
  let open = crate::hyperlinks::osc8_open(text);
  let styled = |piece: String| {
    Span::styled(
      format!("{open}{piece}{}", crate::hyperlinks::OSC8_CLOSE),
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

/// Where `row` sits in a block, read from its head marker.
pub(crate) fn row_wrap(row: &[Span]) -> RowWrap {
  match row.first().map(|span| span.content.as_str()) {
    Some(HEAD) => RowWrap::Head,
    Some(CONTINUATION) => RowWrap::Continuation,
    Some(_) | None => RowWrap::Single,
  }
}

/// The row without its marker span.
pub(crate) fn content(row: &[Span]) -> &[Span] {
  match row_wrap(row) {
    RowWrap::Single => row,
    RowWrap::Head | RowWrap::Continuation => &row[1..],
  }
}

/// Plain rows joined into the logical lines they show: every
/// continuation row appended to the row above it.
#[cfg(test)]
pub(crate) fn logical_lines(rows: &[Line]) -> Vec<String> {
  let mut lines: Vec<String> = Vec::new();
  for row in rows {
    let text = crate::app::plain_row(row);
    match (row_wrap(row), lines.last_mut()) {
      (RowWrap::Continuation, Some(last)) => last.push_str(&text),
      (RowWrap::Continuation | RowWrap::Single | RowWrap::Head, _) => lines.push(text),
    }
  }
  lines
}

#[cfg(test)]
#[path = "soft_wrap_tests.rs"]
mod tests;
