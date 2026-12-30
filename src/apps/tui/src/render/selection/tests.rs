use super::{copy_text, highlight, Cell, Event, Pan, Row, Selection};
use crate::render::style::Modifier;
use crate::Span;

fn row(text: &str) -> Row {
  Row::of(&vec![Span::raw(text)])
}

/// The compiled core is reached: a drag from the second cell of one
/// row to the third of the next copies exactly those cells, and Esc
/// clears the shown range (and is spent).
#[test]
fn a_drag_reaches_the_compiled_model() {
  let rows = [row("hello world"), row("second row")];
  let mut s = Selection::open();
  let at = |row, col| Cell { row, col };
  let press = s.step(&Event::Press {
    at: at(10, 1),
    time: 0,
    row: &rows[0],
  });
  assert_eq!(press.sel, None);
  let drag = s.step(&Event::Drag {
    at: at(11, 2),
    lo: 10,
    hi: 20,
  });
  assert_eq!(drag.sel, Some((at(10, 1), at(11, 2))));
  assert_eq!(drag.pan, Pan::None);
  let release = s.step(&Event::Release { rows: &rows });
  let pieces = release.copy.expect("a release copies");
  assert_eq!(copy_text(&pieces, &rows), "ello world\nsec");
  let esc = s.step(&Event::Esc);
  assert_eq!((esc.sel, esc.eat), (None, true));
  assert!(!s.step(&Event::Esc).eat);
}

/// A soft-wrapped line "a " whose continuation row is all blanks
/// copies "a": the line's trailing blanks go wherever the wrap falls;
/// a blank inside a wrapped line ("a " then "b") stays.
#[test]
fn a_wrapped_line_drops_its_trailing_blanks_across_the_wrap() {
  use crate::render::soft_wrap::RowWrap;
  let wrapped = |head: &str, cont: &str| {
    let mut head_row = row(head);
    head_row.wrap = RowWrap::Head;
    let mut cont_row = row(cont);
    cont_row.wrap = RowWrap::Continuation;
    [head_row, cont_row]
  };
  let at = |row, col| Cell { row, col };
  let copy = |rows: &[Row], end: Cell| {
    let mut s = Selection::open();
    s.step(&Event::Press {
      at: at(0, 0),
      time: 0,
      row: &rows[0],
    });
    s.step(&Event::Drag {
      at: end,
      lo: 0,
      hi: 9,
    });
    let pieces = s.step(&Event::Release { rows }).copy.expect("copies");
    copy_text(&pieces, rows)
  };
  assert_eq!(copy(&wrapped("a ", "  "), at(1, 1)), "a");
  assert_eq!(copy(&wrapped("a ", "b"), at(1, 0)), "a b");
}

#[test]
fn wide_glyphs_and_blanks_cross_as_widths() {
  let r = row("a 你");
  assert_eq!(
    r.glyphs.iter().map(|(_, w)| *w).collect::<Vec<_>>(),
    [1, 0, 2]
  );
  let lit = highlight(&vec![Span::raw("ab你c")], 1, Some(2));
  let reversed: String = lit
    .iter()
    .filter(|s| s.style.add_modifier.contains(Modifier::REVERSED))
    .map(|s| s.content.as_str())
    .collect();
  assert_eq!(reversed, "b你");
}
