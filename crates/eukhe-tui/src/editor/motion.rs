//! Editor cursor movement: word/char motion, jump mode, sticky-column vertical
//! movement over the visual line map.

use super::text_utils::{char_prefix, char_suffix};
use super::{
    is_atomic_marker, is_whitespace_char, word_wrap_line, Editor, JumpDirection, Segment,
    VisualLine,
};
use crate::width::{is_punctuation_char, str_width};

/// Both directions skip whitespace, then one marker or one run of
/// punctuation or word characters. Segments arrive nearest first.
fn word_distance(segments: impl Iterator<Item = Segment>) -> usize {
    let mut segments = segments.peekable();
    let mut distance = 0;
    while let Some(space) = segments
        .next_if(|s| !is_atomic_marker(&s.segment) && s.segment.chars().any(is_whitespace_char))
    {
        distance += space.segment.chars().count();
    }
    let Some(first) = segments.next() else {
        return distance;
    };
    distance += first.segment.chars().count();
    if is_atomic_marker(&first.segment) {
        return distance;
    }
    let punctuation = first.segment.chars().any(is_punctuation_char);
    for next in segments {
        let text = &next.segment;
        if is_atomic_marker(text)
            || text.chars().any(is_punctuation_char) != punctuation
            || (!punctuation && text.chars().any(is_whitespace_char))
        {
            break;
        }
        distance += text.chars().count();
    }
    distance
}

/// A wrapped segment's final boundary belongs to its successor.
fn last_column(lines: &[VisualLine], index: usize) -> usize {
    let line = lines[index];
    if lines
        .get(index + 1)
        .is_some_and(|next| next.logical_line == line.logical_line)
    {
        line.length.saturating_sub(1)
    } else {
        line.length
    }
}

impl Editor {
    // ---- cursor movement --------------------------------------------------

    pub(crate) fn set_cursor_col(&mut self, col: usize) {
        self.cursor_col = col;
        self.preferred_visual_col = None;
        self.snapped_from_cursor_col = None;
    }

    pub(crate) fn move_to_line_start(&mut self) {
        self.last_action = None;
        // Home lands after the hidden bang prefix (TS `moveToLineStart`).
        self.set_cursor_col(self.line_start_col(self.cursor_line));
    }

    pub(crate) fn move_to_line_end(&mut self) {
        self.last_action = None;
        let len = self.lines[self.cursor_line].chars().count();
        self.set_cursor_col(len);
    }

    /// Move to the start of the whole text (TS has no doc jump; the
    /// standard `Ctrl+Home` / macOS `Cmd+Up` editors' motion).
    pub(crate) fn move_to_doc_start(&mut self) {
        self.cursor_line = 0;
        self.move_to_line_start();
    }

    /// Move to the end of the whole text (`Ctrl+End` / `Cmd+Down`).
    pub(crate) fn move_to_doc_end(&mut self) {
        self.cursor_line = self.lines.len() - 1;
        self.move_to_line_end();
    }

    /// The first line of the paragraph containing `line` (paragraphs are
    /// blank-line separated; the bang prefix's line 0 is its own).
    fn paragraph_start(&self, mut line: usize) -> usize {
        while line > 0 && self.lines[line].trim().is_empty() {
            line -= 1;
        }
        while line > 0 && !self.lines[line - 1].trim().is_empty() {
            line -= 1;
        }
        line
    }

    /// The last line of the paragraph containing `line`.
    fn paragraph_end(&self, mut line: usize) -> usize {
        let last = self.lines.len() - 1;
        while line < last && self.lines[line].trim().is_empty() {
            line += 1;
        }
        while line < last && !self.lines[line + 1].trim().is_empty() {
            line += 1;
        }
        line
    }

    /// Move up one paragraph (readline's `backward-paragraph` shape): from
    /// inside a paragraph to its first line; already at the paragraph's
    /// first line, to the previous paragraph's first line. `Ctrl+Up`.
    pub(crate) fn move_paragraph_backward(&mut self) {
        self.cursor_line = self.paragraph_start(self.cursor_line.saturating_sub(1));
        self.move_to_line_start();
    }

    /// Move down one paragraph (readline's `forward-paragraph`):
    /// `Ctrl+Down` lands at the END of the current paragraph's last line;
    /// already at that line, at the next paragraph's end.
    pub(crate) fn move_paragraph_forward(&mut self) {
        let next = (self.cursor_line + 1).min(self.lines.len() - 1);
        self.cursor_line = self.paragraph_end(next);
        self.move_to_line_end();
    }

    pub(crate) fn move_word_backwards(&mut self) {
        self.move_left_by(|segments| word_distance(segments.into_iter().rev()));
    }

    pub(crate) fn move_left(&mut self) {
        self.move_left_by(|segments| segments.last().map_or(1, |g| g.segment.chars().count()));
    }

    fn move_left_by(&mut self, distance: impl FnOnce(Vec<Segment>) -> usize) {
        self.last_action = None;
        // The hidden bang prefix floors the word skip (TS
        // `moveWordBackwards` at or before the line start jumps to the
        // previous line's end).
        let line_start = self.line_start_col(self.cursor_line);
        if self.cursor_col <= line_start {
            if self.cursor_line > 0 {
                self.cursor_line -= 1;
                self.move_to_line_end();
            }
            return;
        }
        let before = char_prefix(&self.lines[self.cursor_line], self.cursor_col);
        let back = distance(self.segment(&before));
        // The hidden bang prefix floors the move (TS
        // `moveCursorHorizontally` clamps at the line start).
        self.set_cursor_col(self.cursor_col.saturating_sub(back).max(line_start));
    }

    pub(crate) fn move_word_forwards(&mut self) {
        self.move_right_by(|segments| word_distance(segments.into_iter()));
    }

    pub(crate) fn move_right(&mut self) {
        if !self.move_right_by(|segments| segments.first().map_or(1, |g| g.segment.chars().count()))
        {
            let lines = self.build_visual_line_map(self.last_width);
            let current = self.find_current_visual_line(&lines);
            self.preferred_visual_col =
                Some(self.cursor_col.saturating_sub(lines[current].start_col));
        }
    }

    /// Only a plain Right remembers the visual column at the end of the document.
    fn move_right_by(&mut self, distance: impl FnOnce(Vec<Segment>) -> usize) -> bool {
        self.last_action = None;
        let line = &self.lines[self.cursor_line];
        if self.cursor_col < line.chars().count() {
            let after = char_suffix(line, self.cursor_col);
            self.set_cursor_col(self.cursor_col + distance(self.segment(&after)));
        } else if self.cursor_line < self.lines.len() - 1 {
            self.cursor_line += 1;
            self.set_cursor_col(0);
        } else {
            return false;
        }
        true
    }

    pub(crate) fn jump_to_char(&mut self, needle: char, direction: JumpDirection) {
        self.last_action = None;
        let current = self.cursor_line;
        let found = match direction {
            JumpDirection::Forward => (current..self.lines.len()).find_map(|line| {
                let start = if line == current {
                    self.cursor_col + 1
                } else {
                    0
                };
                self.lines[line]
                    .chars()
                    .enumerate()
                    .skip(start)
                    .find(|&(_, c)| c == needle)
                    .map(|(col, _)| (line, col))
            }),
            JumpDirection::Backward => (0..=current).rev().find_map(|line| {
                let end = if line == current {
                    self.cursor_col
                } else {
                    usize::MAX
                };
                self.lines[line]
                    .chars()
                    .take(end)
                    .enumerate()
                    .filter(|&(_, c)| c == needle)
                    .map(|(col, _)| (line, col))
                    .last()
            }),
        };
        if let Some((line, col)) = found {
            self.cursor_line = line;
            self.set_cursor_col(col);
        }
    }

    #[must_use]
    pub fn build_visual_line_map(&self, width: usize) -> Vec<VisualLine> {
        let mut visual_lines = Vec::new();
        for (i, line) in self.lines.iter().enumerate() {
            // The hidden bang prefix on line 0 offsets the visual map
            // (TS `buildVisualLineMap` slices the display line first).
            let hidden = self.line_start_col(i);
            let display = char_suffix(line, hidden);
            let line_vis_width = str_width(&display);
            if line_vis_width <= width {
                visual_lines.push(VisualLine {
                    logical_line: i,
                    start_col: hidden,
                    length: display.chars().count(),
                });
            } else {
                for chunk in word_wrap_line(&display, width, Some(self.segment(&display))) {
                    visual_lines.push(VisualLine {
                        logical_line: i,
                        start_col: hidden + chunk.start_index,
                        length: chunk.end_index - chunk.start_index,
                    });
                }
            }
        }
        visual_lines
    }

    fn find_visual_line_at(&self, visual_lines: &[VisualLine], line: usize, col: usize) -> usize {
        // A cursor column inside the hidden bang prefix (a backward
        // `jump_to_char` onto the `!` lands there) maps to the logical
        // line's first visual segment instead of falling through to the
        // whole map's last (TS `findVisualLineAt`'s hidden-prefix arm).
        let hidden = self.line_start_col(line);
        for (i, vl) in visual_lines.iter().enumerate() {
            if vl.logical_line != line {
                continue;
            }
            if hidden > 0 && col < hidden && vl.start_col == hidden {
                return i;
            }
            let offset = col as isize - vl.start_col as isize;
            let is_last_segment =
                i == visual_lines.len() - 1 || visual_lines[i + 1].logical_line != vl.logical_line;
            if offset >= 0
                && (offset < vl.length as isize
                    || (is_last_segment && offset == vl.length as isize))
            {
                return i;
            }
        }
        visual_lines.len().saturating_sub(1)
    }

    fn find_current_visual_line(&self, visual_lines: &[VisualLine]) -> usize {
        self.find_visual_line_at(visual_lines, self.cursor_line, self.cursor_col)
    }

    fn compute_vertical_move_column(
        &mut self,
        current_visual_col: usize,
        source_max: usize,
        target_max: usize,
    ) -> usize {
        let preferred = self
            .preferred_visual_col
            .filter(|_| current_visual_col >= source_max)
            .unwrap_or(current_visual_col);
        if target_max < current_visual_col || target_max < preferred {
            self.preferred_visual_col = Some(preferred);
            return target_max;
        }
        self.preferred_visual_col = None;
        preferred
    }

    fn move_to_visual_line(
        &mut self,
        visual_lines: &[VisualLine],
        current_visual_line: usize,
        target_visual_line: usize,
    ) {
        let current_vl = &visual_lines[current_visual_line];
        let target_vl = &visual_lines[target_visual_line];
        let current_visual_col = if let Some(snapped) = self.snapped_from_cursor_col {
            let vl_idx = self.find_visual_line_at(visual_lines, current_vl.logical_line, snapped);
            snapped.saturating_sub(visual_lines[vl_idx].start_col)
        } else {
            self.cursor_col.saturating_sub(current_vl.start_col)
        };
        let source_max = last_column(visual_lines, current_visual_line);
        let target_max = last_column(visual_lines, target_visual_line);
        let move_to_visual_col =
            self.compute_vertical_move_column(current_visual_col, source_max, target_max);

        self.cursor_line = target_vl.logical_line;
        let target_col = target_vl.start_col + move_to_visual_col;
        let logical_len = self.lines[target_vl.logical_line].chars().count();
        self.cursor_col = target_col.min(logical_len);

        // Snap to atomic segment boundaries so the cursor never lands mid-marker.
        for seg in self.segment(&self.lines[self.cursor_line]) {
            if seg.index > self.cursor_col {
                break;
            }
            let seg_len = seg.segment.chars().count();
            if seg_len > 1 && self.cursor_col < seg.index + seg_len {
                let is_continuation = seg.index < target_vl.start_col;
                let is_moving_down = target_visual_line > current_visual_line;
                if is_continuation && is_moving_down {
                    let seg_end = seg.index + seg_len;
                    let mut next = target_visual_line + 1;
                    while next < visual_lines.len()
                        && visual_lines[next].logical_line == target_vl.logical_line
                        && visual_lines[next].start_col < seg_end
                    {
                        next += 1;
                    }
                    if next < visual_lines.len() {
                        self.move_to_visual_line(visual_lines, current_visual_line, next);
                        return;
                    }
                }
                self.snapped_from_cursor_col = Some(self.cursor_col);
                self.cursor_col = seg.index;
                return;
            }
        }
        self.snapped_from_cursor_col = None;
    }

    pub(crate) fn move_vertical(&mut self, delta: isize) {
        self.last_action = None;
        let lines = self.build_visual_line_map(self.last_width);
        let current = self.find_current_visual_line(&lines);
        if let Some(target) = current
            .checked_add_signed(delta)
            .filter(|&target| target < lines.len())
        {
            self.move_to_visual_line(&lines, current, target);
        }
    }

    pub(crate) fn page_scroll(&mut self, direction: isize) {
        self.last_action = None;
        let page_size = (f32::from(self.terminal_rows) * 0.3).floor().max(5.0) as usize;
        let visual_lines = self.build_visual_line_map(self.last_width);
        if visual_lines.is_empty() {
            return;
        }
        let current = self.find_current_visual_line(&visual_lines);
        let target = (current as isize + direction * page_size as isize)
            .clamp(0, visual_lines.len() as isize - 1) as usize;
        self.move_to_visual_line(&visual_lines, current, target);
    }

    pub(crate) fn is_on_first_visual_line(&self) -> bool {
        let vl = self.build_visual_line_map(self.last_width);
        self.find_current_visual_line(&vl) == 0
    }

    pub(crate) fn is_on_last_visual_line(&self) -> bool {
        let vl = self.build_visual_line_map(self.last_width);
        !vl.is_empty() && self.find_current_visual_line(&vl) == vl.len() - 1
    }
}

#[cfg(test)]
mod tests {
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
}
