use unicode_segmentation::UnicodeSegmentation;

use crate::style::Style;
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
    let text = crate::app::plain_row(row);
    match (row_wrap(row), lines.last_mut()) {
      (RowWrap::Continuation, Some(last)) => last.push_str(&text),
      (RowWrap::Continuation | RowWrap::Single | RowWrap::Head, _) => lines.push(text),
    }
  }
  lines
}

#[cfg(test)]
mod tests {
  use super::*;

  fn plain(rows: &[Line]) -> Vec<String> {
    rows.iter().map(crate::app::plain_row).collect()
  }

  #[test]
  fn a_long_text_fills_every_row_but_the_last() {
    let rows = rows(" ", "abcdefghij", Style::default(), 4);
    assert_eq!(plain(&rows), [" abc", "defg", "hij"]);
    assert_eq!(
      rows.iter().map(|row| row_wrap(row)).collect::<Vec<_>>(),
      [RowWrap::Head, RowWrap::Continuation, RowWrap::Continuation]
    );
    assert_eq!(logical_lines(&rows), [" abcdefghij"]);
  }

  #[test]
  fn a_text_that_fits_is_one_plain_row() {
    let rows = rows(" ", "abc", Style::default(), 4);
    assert_eq!(plain(&rows), [" abc"]);
    assert_eq!(row_wrap(&rows[0]), RowWrap::Single);
  }

  #[test]
  fn no_row_is_wider_than_the_screen() {
    for width in [1usize, 2, 3, 4, 7] {
      for indent in ["", " ", "  ", "│ "] {
        let block = rows(
          indent,
          "ab\u{4e2d}\u{4e2d}c\u{1f680}de",
          Style::default(),
          width,
        );
        assert_ne!(block.len(), 0);
        for row in &block {
          assert!(
            crate::width::line_width(crate::soft_wrap::content(row)) <= width,
            "width {width} indent {indent:?}: {:?}",
            crate::app::plain_row(row)
          );
        }
      }
    }
  }

  #[test]
  fn a_grapheme_wider_than_the_row_is_dropped() {
    let block = rows("", "ab\u{4e2d}\u{4e2d}", Style::default(), 1);
    assert_eq!(plain(&block), ["a", "b"]);
    let block = rows("", "\u{4e2d}\u{4e2d}", Style::default(), 1);
    assert_eq!(plain(&block), [""]);
  }

  #[test]
  fn a_wide_indent_is_clipped_to_the_screen() {
    let block = rows("    ", "abcdef", Style::default(), 2);
    assert_eq!(plain(&block), ["  ", "ab", "cd", "ef"]);
  }

  #[test]
  fn every_piece_links_the_whole_text() {
    let rows = rows("", "abcdef", Style::default(), 3);
    let open = crate::hyperlinks::osc8_open("abcdef");
    assert_eq!(
      content(&rows[0])[1].content,
      format!("{open}abc\x1b]8;;\x1b\\")
    );
    assert_eq!(
      content(&rows[1])[0].content,
      format!("{open}def\x1b]8;;\x1b\\")
    );
  }
}
