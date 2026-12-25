use super::text_utils::{char_at, char_prefix, char_suffix};
#[cfg(test)]
use super::PasteDisposition;
use super::{Editor, EditorEvent, LastAction};

impl Editor {
  #[must_use]
  pub fn has_selection(&self) -> bool {
    self.selection_range().is_some()
  }

  pub fn clear_selection(&mut self) {
    self.selection_anchor = None;
  }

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

  pub(super) fn extend_selection(&mut self, motion: fn(&mut Editor)) {
    if self.selection_anchor.is_none() {
      let col = self.cursor_col.max(self.line_start_col(self.cursor_line));
      self.selection_anchor = Some((self.cursor_line, col));
    }
    motion(self);
    if !self.has_selection() {
      self.selection_anchor = None;
    }
  }

  pub(crate) fn select_all(&mut self) {
    self.selection_anchor = Some((0, self.line_start_col(0)));
    self.move_to_doc_end();
    if !self.has_selection() {
      self.selection_anchor = None;
    }
  }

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

  pub(crate) fn cut_selection(&mut self) -> Option<String> {
    let text = self.selection_text()?;
    self.delete_selection().ok()?;
    self.kill_ring.push(&text, false, false);
    self.last_action = Some(LastAction::Kill);
    Some(text)
  }

  pub(crate) fn copy_selection(&mut self) -> Option<String> {
    let text = self.selection_text()?;
    self.kill_ring.push(&text, false, false);
    self.last_action = None;
    Some(text)
  }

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
