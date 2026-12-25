use super::*;

fn editor(text: &str) -> Editor {
  let mut editor = Editor::new();
  editor.set_text(text);
  editor
}

#[test]
fn a_click_places_the_caret_at_the_clicked_column() {
  let mut editor = editor("hello world");
  editor.place_cursor_from_click(40, 0, 5);
  assert_eq!(editor.get_cursor(), (0, 5));
}

#[test]
fn a_click_past_the_rows_text_lands_at_its_end() {
  let mut editor = editor("hello");
  editor.place_cursor_from_click(40, 0, 50);
  assert_eq!(editor.get_cursor(), (0, 5));
}

#[test]
fn a_click_before_a_wide_cell_snaps_in_front_of_it() {
  let mut editor = editor("日本語 x");
  // `日` covers columns 0-1: the left edge snaps in front.
  editor.place_cursor_from_click(40, 0, 0);
  assert_eq!(editor.get_cursor(), (0, 0));
}

#[test]
fn a_click_past_a_wide_cells_midpoint_snaps_after_it() {
  let mut editor = editor("日本語 x");
  // Column 1 is `日`'s midpoint: the caret lands after it, and
  // column 2 falls on `本`'s left edge (in front of it).
  editor.place_cursor_from_click(40, 0, 1);
  assert_eq!(editor.get_cursor(), (0, 1));
  editor.place_cursor_from_click(40, 0, 2);
  assert_eq!(editor.get_cursor(), (0, 1));
}

#[test]
fn a_click_on_a_wrapped_row_places_the_caret_at_the_wrap_point() {
  let mut editor = editor("aaaaaaaaaabbbbbbbbbb");
  editor.place_cursor_from_click(10, 1, 0);
  assert_eq!(editor.get_cursor(), (0, 10));
  editor.place_cursor_from_click(10, 1, 5);
  assert_eq!(editor.get_cursor(), (0, 15));
}

#[test]
fn a_click_cancels_a_shift_arrow_selection() {
  let mut editor = editor("hello world");
  // Shift+right extends the selection: the anchor sits at the
  // line's start with the caret after `h`.
  editor.set_cursor_for_tests(0, 0);
  editor.handle_input("shift+right");
  assert!(editor.selection_range().is_some(), "the selection opened");
  editor.place_cursor_from_click(40, 0, 5);
  assert_eq!(editor.selection_range(), None, "the click cancelled it");
  assert_eq!(editor.get_cursor(), (0, 5));
}

#[test]
fn a_click_on_a_later_source_line_moves_the_caret_to_it() {
  let mut editor = Editor::new();
  editor.set_text("first\nsecond");
  editor.place_cursor_from_click(40, 1, 3);
  assert_eq!(editor.get_cursor(), (1, 3));
}
