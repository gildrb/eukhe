//! Editor layout for rendering: layout lines, scroll window, cursor position.

use super::text_utils::char_suffix;
use super::{word_wrap_line, Editor, LayoutLine};
use crate::width::str_width;

impl Editor {
    /// Build layout lines for a given content width (port of layoutText).
    #[must_use]
    pub fn layout_text(&self, content_width: usize) -> Vec<LayoutLine> {
        let mut layout_lines = Vec::new();
        if self.lines.is_empty() {
            layout_lines.push(LayoutLine {
                text: String::new(),
                has_cursor: true,
                cursor_pos: 0,
                source_line: 0,
                source_start: 0,
            });
            return layout_lines;
        }
        for (i, line) in self.lines.iter().enumerate() {
            let is_current = i == self.cursor_line;
            // The hidden bang prefix on line 0 renders as the prompt
            // prefix: the display line starts after it (TS `layoutText`
            // slices `line.slice(hiddenPrefixLength)` first).
            let hidden = self.line_start_col(i);
            let display = char_suffix(line, hidden);
            // Cursor positions are display-relative (TS
            // `cursorPos - hiddenPrefixLength` floors at 0).
            let cursor_pos = self.cursor_col.saturating_sub(hidden);
            if str_width(&display) <= content_width {
                layout_lines.push(LayoutLine {
                    has_cursor: is_current,
                    cursor_pos: if is_current && !display.is_empty() {
                        cursor_pos
                    } else {
                        0
                    },
                    text: display,
                    source_line: i,
                    source_start: hidden,
                });
            } else {
                let chunks = word_wrap_line(&display, content_width, Some(self.segment(&display)));
                let last = chunks.len() - 1;
                for (index, chunk) in chunks.into_iter().enumerate() {
                    let has_cursor = is_current
                        && cursor_pos >= chunk.start_index
                        && (index == last || cursor_pos < chunk.end_index);
                    let adjusted = if !has_cursor {
                        0
                    } else if index == last {
                        cursor_pos - chunk.start_index
                    } else {
                        (cursor_pos - chunk.start_index).min(chunk.text.chars().count())
                    };
                    layout_lines.push(LayoutLine {
                        text: chunk.text,
                        has_cursor,
                        cursor_pos: adjusted,
                        source_line: i,
                        source_start: hidden + chunk.start_index,
                    });
                }
            }
        }
        layout_lines
    }

    /// Compute the scroll window and the visible layout lines. Returns
    /// (visible lines, scroll offset, lines hidden above, lines hidden below).
    pub fn visible_window(
        &mut self,
        width: usize,
        terminal_rows: u16,
    ) -> (Vec<LayoutLine>, usize, usize, usize) {
        self.last_width = width.max(1);
        self.terminal_rows = terminal_rows;
        let mut layout_lines = self.layout_text(self.last_width);
        let max_visible = (f32::from(terminal_rows) * 0.3).floor().max(5.0) as usize;
        let cursor_line_index = layout_lines.iter().position(|l| l.has_cursor).unwrap_or(0);
        if cursor_line_index < self.scroll_offset {
            self.scroll_offset = cursor_line_index;
        } else if cursor_line_index >= self.scroll_offset + max_visible {
            self.scroll_offset = cursor_line_index + 1 - max_visible;
        }
        let max_scroll = layout_lines.len().saturating_sub(max_visible);
        self.scroll_offset = self.scroll_offset.min(max_scroll);
        let end = (self.scroll_offset + max_visible).min(layout_lines.len());
        let below = layout_lines.len().saturating_sub(end);
        layout_lines.truncate(end);
        let visible: Vec<LayoutLine> = layout_lines.split_off(self.scroll_offset);
        (visible, self.scroll_offset, self.scroll_offset, below)
    }
}
