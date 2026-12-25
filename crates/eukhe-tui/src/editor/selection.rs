use super::text_utils::{char_at, char_prefix, char_suffix};
#[cfg(test)]
use super::PasteDisposition;
use super::{Editor, EditorEvent, LastAction};

impl Editor {
  /// A selection is active: the anchor plus cursor produce a non-empty
  /// range after the hidden-prefix clamp. An anchor whose span the clamp
  /// floors away (a cursor parked inside the bang prefix) is a phantom
  /// the editor treats as no selection at all -- every consumer gates on
  /// this, so no stale anchor can wedge Backspace or the insert path.
  #[must_use]
  pub fn has_selection(&self) -> bool {
    self.selection_range().is_some()
  }

  /// Drop the selection, keeping the cursor (the plain motions and a
  /// first Escape press land here).
  pub fn clear_selection(&mut self) {
    self.selection_anchor = None;
  }

  /// The selection as a normalized (start, end) pair of (line, col)
  /// positions, `None` when nothing is selected. Positions compare as
  /// tuples, so `start` is always the earlier one.
  #[must_use]
  pub fn selection_range(&self) -> Option<((usize, usize), (usize, usize))> {
    let anchor = self.selection_anchor?;
    let cursor = (self.cursor_line, self.cursor_col);
    if anchor == cursor {
      return None;
    }
    let start = anchor.min(cursor);
    let end = anchor.max(cursor);
    let start = (start.0, start.1.max(self.line_start_col(start.0)));
    if start == end {
      return None;
    }
    Some((start, end))
  }

  /// The selected text, lines joined with `\n`.
  #[must_use]
  pub fn selection_text(&self) -> Option<String> {
    let ((start_line, start_col), (end_line, end_col)) = self.selection_range()?;
    if start_line == end_line {
      let line = &self.lines[start_line];
      return Some(char_suffix(&char_prefix(line, end_col), start_col));
    }
    let mut out = String::new();
    let first = char_suffix(&self.lines[start_line], start_col);
    out.push_str(&first);
    for line in &self.lines[start_line + 1..end_line] {
      out.push('\n');
      out.push_str(line);
    }
    out.push('\n');
    out.push_str(&char_prefix(&self.lines[end_line], end_col));
    Some(out)
  }

  /// Extend the selection by running `motion`: the first extension
  /// anchors at the cursor, later ones keep the anchor.
  pub(super) fn extend_selection(&mut self, motion: fn(&mut Editor)) {
    if self.selection_anchor.is_none() {
      let col = self.cursor_col.max(self.line_start_col(self.cursor_line));
      self.selection_anchor = Some((self.cursor_line, col));
    }
    motion(self);
    if !self.has_selection() {
      // The motion collapsed back onto the anchor: the selection is
      // empty, so drop it (shift+left at the anchor round-trip).
      self.selection_anchor = None;
    }
  }

  /// Select the whole text (macOS `Cmd+A` / editors' select-all): the
  /// anchor at the first character (past any hidden bang prefix), the
  /// cursor at the end.
  pub(crate) fn select_all(&mut self) {
    self.selection_anchor = Some((0, self.line_start_col(0)));
    self.move_to_doc_end();
    if !self.has_selection() {
      self.selection_anchor = None;
    }
  }

  /// Remove the selection from the buffer (the caller owns the undo
  /// push; the cursor lands at the selection's start).
  pub(super) fn remove_selection(&mut self) {
    let Some(((start_line, start_col), (end_line, end_col))) = self.selection_range() else {
      return;
    };
    let head = char_prefix(&self.lines[start_line], start_col);
    let tail = char_suffix(&self.lines[end_line], end_col);
    self.lines[start_line] = format!("{head}{tail}");
    self.lines.drain(start_line + 1..=end_line);
    self.cursor_line = start_line;
    self.set_cursor_col(start_col);
    self.selection_anchor = None;
  }

  /// Delete the active selection, undoable as one edit. `Ok(())` when a
  /// selection existed, `Err(())` when nothing was selected.
  pub(crate) fn delete_selection(&mut self) -> Result<(), ()> {
    if !self.has_selection() {
      return Err(());
    }
    self.push_undo_snapshot();
    self.history_index = -1;
    self.last_action = None;
    self.remove_selection();
    self.emit(EditorEvent::Changed(self.get_text()));
    self.refresh_autocomplete_after_edit(true);
    Ok(())
  }

  /// Cut the active selection: the text onto the kill ring (a following
  /// `tui.editor.yank` pastes it back), the buffer without it, and the
  /// `ClipboardWrite` event for the host's copy chain.
  pub(crate) fn cut_selection(&mut self) -> Option<String> {
    let text = self.selection_text()?;
    self.delete_selection().ok()?;
    self.kill_ring.push(&text, false, false);
    self.last_action = Some(LastAction::Kill);
    Some(text)
  }

  /// Copy the active selection to the kill ring and the host clipboard
  /// (the buffer and cursor stay untouched).
  pub(crate) fn copy_selection(&mut self) -> Option<String> {
    let text = self.selection_text()?;
    self.kill_ring.push(&text, false, false);
    self.last_action = None;
    Some(text)
  }

  /// Swap the characters around the cursor (readline's `transpose-chars`,
  /// `Ctrl+T`): at the line end the last two swap, at the line start the
  /// first two do.
  pub(crate) fn transpose_chars(&mut self) {
    self.history_index = -1;
    self.last_action = None;
    let line = self.lines[self.cursor_line].clone();
    let len = line.chars().count();
    let line_start = self.line_start_col(self.cursor_line);
    if len - line_start < 2 {
      return;
    }
    let col = if self.cursor_col >= len {
      len - 1
    } else {
      self.cursor_col.max(line_start + 1)
    };
    self.push_undo_snapshot();
    self.selection_anchor = None;
    let head = char_prefix(&line, col - 1);
    let first = char_at(&line, col - 1).unwrap_or_default().to_string();
    let second = char_at(&line, col).unwrap_or_default().to_string();
    let tail = char_suffix(&line, col + 1);
    self.lines[self.cursor_line] = format!("{head}{second}{first}{tail}");
    self.set_cursor_col(col + 1);
    self.emit(EditorEvent::Changed(self.get_text()));
    self.refresh_autocomplete_after_edit(true);
  }
}

#[cfg(test)]
#[path = "selection_tests.rs"]
mod tests;
