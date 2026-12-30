use super::*;

fn plain(rows: &[Line]) -> Vec<String> {
  rows
    .iter()
    .map(crate::interaction::app::plain_row)
    .collect()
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

/// No row of a block is wider than the screen, at any width: the
/// rows are written back to back under autowrap, and one row wider
/// than the screen would wrap on the terminal and desync the row
/// count the writer tracks (every later frame fails its check).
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
          crate::render::width::line_width(crate::render::soft_wrap::content(row)) <= width,
          "width {width} indent {indent:?}: {:?}",
          crate::interaction::app::plain_row(row)
        );
      }
    }
  }
}

/// A grapheme wider than a whole row is dropped, not laid out past
/// the edge; a text with only such graphemes is one empty row.
#[test]
fn a_grapheme_wider_than_the_row_is_dropped() {
  let block = rows("", "ab\u{4e2d}\u{4e2d}", Style::default(), 1);
  assert_eq!(plain(&block), ["a", "b"]);
  let block = rows("", "\u{4e2d}\u{4e2d}", Style::default(), 1);
  assert_eq!(plain(&block), [""]);
}

/// An indent wider than the screen is clipped to the screen's own
/// first row instead of overflowing it.
#[test]
fn a_wide_indent_is_clipped_to_the_screen() {
  let block = rows("    ", "abcdef", Style::default(), 2);
  assert_eq!(plain(&block), ["  ", "ab", "cd", "ef"]);
}

#[test]
fn every_piece_links_the_whole_text() {
  let rows = rows("", "abcdef", Style::default(), 3);
  let open = crate::render::hyperlinks::osc8_open("abcdef");
  assert_eq!(
    content(&rows[0])[1].content,
    format!("{open}abc\x1b]8;;\x1b\\")
  );
  assert_eq!(
    content(&rows[1])[0].content,
    format!("{open}def\x1b]8;;\x1b\\")
  );
}
