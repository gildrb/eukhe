use super::{Editor, Segment};
use crate::width::str_width;

/// One source-line char span, `[from, to)`.
fn char_span(line: &str, from: usize, to: usize) -> String {
  line
    .chars()
    .skip(from)
    .take(to.saturating_sub(from))
    .collect()
}

impl Editor {
  /// Place the caret at the clicked cell: `click_row` indexes the
  /// editor's visible content rows, `click_col` is the column relative
  /// to the row's text start, and `content_width` is the width the
  /// rendered layout wrapped at.
  pub fn place_cursor_from_click(
    &mut self,
    content_width: usize,
    click_row: usize,
    click_col: usize,
  ) {
    let layout = self.layout_text(content_width.max(1));
    let Some(line) = layout.get(self.scroll_offset + click_row) else {
      return;
    };
    let Some(source_line) = self.lines.get(line.source_line) else {
      return;
    };
    let segments = self.segment(source_line);
    // The chunk this row renders: `[from, to)` in source chars.
    let from = line.source_start;
    let to = from + line.text.chars().count();
    let mut chunk_col = 0usize;
    let mut placed = to;
    for segment in &segments {
      let seg_end = segment.index + segment.segment.chars().count();
      if seg_end <= from {
        continue;
      }
      if segment.index >= to {
        break;
      }
      let slice_start = segment.index.max(from);
      let in_chunk = str_width(&char_span(source_line, slice_start, seg_end.min(to)));
      if chunk_col + in_chunk > click_col {
        // The click lands inside this segment: past its visible
        // midpoint the caret snaps after it, before it otherwise.
        let within =
          str_width(&char_span(source_line, segment.index, slice_start)) + (click_col - chunk_col);
        placed = if 2 * within >= str_width(&segment.segment) {
          seg_end
        } else {
          segment.index
        };
        break;
      }
      chunk_col += in_chunk;
    }
    placed = snap_cursor_offset(&segments, placed);
    self.selection_anchor = None;
    self.last_action = None;
    self.cursor_line = line.source_line;
    self.set_cursor_col(placed);
  }
}

/// Snap an offset sitting inside an atomic segment (a paste marker) to
/// its nearest boundary (TS `snapCursorOffset`, char-length midpoint).
fn snap_cursor_offset(segments: &[Segment], offset: usize) -> usize {
  for segment in segments {
    let seg_end = segment.index + segment.segment.chars().count();
    if segment.index >= offset {
      break;
    }
    if offset < seg_end {
      return if 2 * (offset - segment.index) >= segment.segment.chars().count() {
        seg_end
      } else {
        segment.index
      };
    }
  }
  offset
}

#[cfg(test)]
#[path = "click_tests.rs"]
mod tests;
