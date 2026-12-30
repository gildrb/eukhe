use super::*;

fn ed() -> Editor {
  Editor::new()
}

/// A backward jump onto the hidden bang prefix lands the cursor before
/// the prefix (TS `jumpToChar` assigns the raw index); the visual-line
/// lookup maps that column to the logical line's FIRST visual segment
/// (TS `findVisualLineAt`'s hidden-prefix arm), never to the whole
/// map's last visual line, and vertical motion consumes the mapped
/// line.
#[test]
fn a_backward_jump_onto_the_bang_prefix_stays_on_the_first_visual_line() {
  let mut e = ed();
  e.set_text("!echo hi\nsecond line");
  e.move_to_line_end();
  e.handle_input("ctrl+alt+]");
  e.handle_input("!");
  assert_eq!(
    e.get_cursor(),
    (0, 0),
    "the backward jump landed on the hidden prefix"
  );
  assert!(
    e.is_on_first_visual_line(),
    "a pre-prefix cursor maps to the first visual line"
  );
  assert!(
    !e.is_on_last_visual_line(),
    "a pre-prefix cursor never maps to the map's last visual line"
  );
  e.handle_input("down");
  assert_eq!(
    e.get_cursor().0,
    1,
    "vertical motion from the pre-prefix column moves to the next line"
  );
}

#[test]
fn visual_map_wrap() {
  let mut e = ed();
  e.set_text("aaaaaaaaaa bbbbbbbbbb");
  let vl = e.build_visual_line_map(10);
  // The trailing space of chunk 1 wraps to its own visual line (TS parity).
  assert_eq!(vl.len(), 3);
  assert_eq!(vl[0].length, 10);
  assert_eq!(vl[1].length, 1);
  assert_eq!(vl[0].logical_line, 0);
  assert_eq!(vl[1].logical_line, 0);
}
