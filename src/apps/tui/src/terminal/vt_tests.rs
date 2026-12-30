use super::*;

#[test]
fn a_wide_glyph_takes_two_cells_and_wraps_whole() {
  let mut vt = Vt::new(4, 3);
  vt.feed("a界b\r\nabc界");
  assert_eq!(vt.all(), ["a界b", "abc", "界"]);
  assert_eq!(vt.logical(), ["a界b", "abc界"]);
  assert_eq!(vt.cursor(), Pos { row: 2, col: 2 });
}

#[test]
fn overwriting_half_a_wide_glyph_blanks_the_other_half() {
  let mut vt = Vt::new(6, 2);
  vt.feed("界界\rx\x1b[3Cy");
  assert_eq!(vt.all(), ["x 界y"]);
  vt.feed("\r\n e\u{301}\u{301}!");
  assert_eq!(vt.all(), ["x 界y", " e\u{301}\u{301}!"]);
}

#[test]
fn autowrap_off_overwrites_the_last_cell() {
  let mut vt = Vt::new(4, 2);
  vt.feed("\x1b[?7labcdef\x1b[?7h\r\n\x1b[2Kxy\x1b]8;;https://x\x1b\\z\x1b]8;;\x07");
  assert_eq!(vt.all(), ["abcf", "xyz"]);
  assert_eq!(vt.logical(), ["abcf", "xyz"]);
}

#[test]
fn a_resize_reflows_lines_and_the_cursor_follows_its_cell() {
  let mut vt = Vt::new(10, 10);
  vt.feed("0123456789abcde\r\n\x1b[?7lABCDEFGHIJ\x1b[?7h\r\nz");
  assert_eq!(vt.all(), ["0123456789", "abcde", "ABCDEFGHIJ", "z"]);
  vt.feed("\x1b[2A\r\x1b[3C");
  assert_eq!(vt.cursor(), Pos { row: 1, col: 3 });
  vt.resize(4, 10);
  assert_eq!(
    vt.all(),
    ["0123", "4567", "89ab", "cde", "ABCD", "EFGH", "IJ", "z"]
  );
  assert_eq!(vt.logical(), ["0123456789abcde", "ABCDEFGHIJ", "z"]);
  assert_eq!(vt.cursor(), Pos { row: 3, col: 1 });
  vt.resize(10, 10);
  assert_eq!(vt.all(), ["0123456789", "abcde", "ABCDEFGHIJ", "z"]);
  assert_eq!(vt.cursor(), Pos { row: 1, col: 3 });
  let mut marks = [Pos { row: 2, col: 9 }];
  vt.resize_marked(3, 10, &mut marks);
  assert_eq!(marks, [Pos { row: 8, col: 0 }]);
  // A shorter screen keeps the cursor row on it: rows above go to
  // scrollback, rows past the bottom are cut.
  vt.resize(3, 4);
  assert_eq!(vt.scrollback_len(), 4);
  assert_eq!(vt.cursor(), Pos { row: 4, col: 1 });
  assert_eq!(
    vt.all(),
    ["012", "345", "678", "9ab", "cde", "ABC", "DEF", "GHI"]
  );
}

/// Any input, cut anywhere, leaves the cursor on the grid and no row
/// wider than the screen.
#[test]
fn arbitrary_input_never_panics() {
  const PIECES: [&str; 24] = [
    "\x1b",
    "[",
    "?",
    "7",
    "l",
    "h",
    ";",
    "A",
    "J",
    "K",
    "2",
    "3",
    "]8;;u",
    "\x07",
    "\\",
    "界",
    "e\u{301}",
    "\n",
    "\r",
    "x",
    "\x1b[999999999999999999999B",
    "_G",
    "\u{9c}",
    "\t",
  ];
  let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
  let mut next = move |bound: usize| {
    seed ^= seed << 13;
    seed ^= seed >> 7;
    seed ^= seed << 17;
    (seed % bound as u64) as usize
  };
  for _ in 0..200 {
    let mut vt = Vt::new(1 + next(6), 1 + next(4));
    for _ in 0..40 {
      let text: String = (0..=next(12)).map(|_| PIECES[next(PIECES.len())]).collect();
      vt.feed(&text);
      if next(8) == 0 {
        vt.resize(1 + next(6), 1 + next(4));
      }
      assert!(vt.row < vt.height && vt.col < vt.width);
      assert_eq!(vt.grid.len(), vt.height);
      assert!(vt.rows().all(|row| row.cells.len() <= vt.width));
    }
  }
}
