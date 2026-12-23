//! One pane frame: Eukhe's styled lines painted as an ANSI screen in a
//! helper pane. Each row is positioned explicitly so a frame is
//! self-contained and a resize repaints every cell.

use crate::ansi::line_to_ansi;
use crate::width::{pad_line, truncate_line};
use crate::Line;

/// The full-screen ANSI update for `rows` in a `width` x `height` pane.
pub fn ansi_frame(rows: &[Line], width: usize, height: usize) -> String {
  use std::fmt::Write as _;
  let mut out = String::from("\x1b[?2026h\x1b[?25l");
  for row in 0..height {
    let _ = write!(out, "\x1b[{};1H", row + 1);
    if let Some(line) = rows.get(row) {
      let line = pad_line(truncate_line(line, width, ""), width);
      out.push_str(&line_to_ansi(&line));
    }
    out.push_str("\x1b[0m\x1b[K");
  }
  out.push_str("\x1b[0m\x1b[?2026l");
  out
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::Span;

  #[test]
  fn frame_positions_rows_and_cuts_to_width() {
    let rows = vec![vec![Span::raw("abcdef")], vec![Span::raw("second")]];
    let frame = ansi_frame(&rows, 3, 3);
    assert!(frame.starts_with("\x1b[?2026h\x1b[?25l"));
    assert!(frame.ends_with("\x1b[0m\x1b[?2026l"));
    assert!(frame.contains("\x1b[1;1H"));
    assert!(frame.contains("\x1b[3;1H"));
    assert!(frame.contains("abc"));
    assert!(!frame.contains("abcd"));
    assert!(frame.contains("sec"));
  }
}
