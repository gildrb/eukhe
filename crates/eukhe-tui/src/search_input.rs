use unicode_segmentation::UnicodeSegmentation;

use crate::keybindings::KeybindingsManager;
use crate::width::{is_punctuation_char, is_whitespace_char};

/// The single-line search input (TS `Input`): value, cursor, undo stack,
/// and an Emacs-style kill ring. Dispatch happens through the shared
/// keybinding manager; the model selector owns when keys reach it.
#[derive(Debug, Clone)]
pub(crate) struct SearchInput {
  value: String,
  /// UTF-8 byte boundary, possibly inside a grapheme. The renderer counts characters.
  cursor: usize,
  undo_stack: Vec<(String, usize)>,
  kill_ring: Vec<String>,
  last_action: LastAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum LastAction {
  #[default]
  None,
  Kill,
  Yank,
  TypeWord,
}

impl SearchInput {
  pub(crate) fn new() -> Self {
    SearchInput {
      value: String::new(),
      cursor: 0,
      undo_stack: Vec::new(),
      kill_ring: Vec::new(),
      last_action: LastAction::None,
    }
  }

  pub(crate) fn value(&self) -> &str {
    &self.value
  }

  pub(crate) fn cursor(&self) -> usize {
    self.value[..self.cursor].chars().count()
  }

  /// TS `setValue`: the cursor never moves past the new value (the
  /// caret-clamp behavior is pinned by
  /// `set_value_keeps_the_cursor_inside_the_value`).
  #[cfg(test)]
  pub(crate) fn set_value(&mut self, value: &str) {
    self.cursor = crate::prompt_highlight::char_slice(value, 0, self.cursor()).len();
    value.clone_into(&mut self.value);
  }

  /// Prefill a fresh filter from a typed partial (`/model <partial>` +
  /// Tab): the value lands whole and the caret sits at its end, so the
  /// next keystroke extends the filter and Backspace deletes the tail.
  /// Unlike `set_value` (TS `setValue`), which only clamps a caret
  /// already placed inside the value.
  pub(crate) fn prefill(&mut self, value: &str) {
    value.clone_into(&mut self.value);
    self.cursor = value.len();
  }

  fn push_undo(&mut self) {
    self.undo_stack.push((self.value.clone(), self.cursor));
  }

  fn kill_to(&mut self, edge: usize) {
    if edge == self.cursor {
      return;
    }
    self.push_undo();
    let start = edge.min(self.cursor);
    let end = edge.max(self.cursor);
    let deleted = &self.value[start..end];
    match (self.last_action, self.kill_ring.last_mut()) {
      (LastAction::Kill, Some(last)) if edge < self.cursor => last.insert_str(0, deleted),
      (LastAction::Kill, Some(last)) => last.push_str(deleted),
      (LastAction::None | LastAction::Yank | LastAction::TypeWord, _)
      | (LastAction::Kill, None) => self.kill_ring.push(deleted.to_owned()),
    }
    self.value.replace_range(start..end, "");
    self.cursor = start;
    self.last_action = LastAction::Kill;
  }

  /// One key id (TS `Input.handleInput`, printable + edit bindings).
  pub(crate) fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) {
    let matches = kb.matcher(key);
    if matches("tui.editor.undo") {
      if let Some((value, cursor)) = self.undo_stack.pop() {
        self.value = value;
        self.cursor = cursor;
        self.last_action = LastAction::None;
      }
      return;
    }
    if matches("tui.editor.deleteCharBackward") {
      // TS `handleBackspace`: delete one whole grapheme cluster.
      self.last_action = LastAction::None;
      if let Some(start) = self.previous_boundary() {
        self.push_undo();
        self.value.replace_range(start..self.cursor, "");
        self.cursor = start;
      }
      return;
    }
    if matches("tui.editor.deleteCharForward") {
      // TS `handleForwardDelete`: delete one whole grapheme cluster.
      self.last_action = LastAction::None;
      if let Some(end) = self.next_boundary() {
        self.push_undo();
        self.value.replace_range(self.cursor..end, "");
      }
      return;
    }
    if matches("tui.editor.deleteWordBackward") {
      self.kill_to(word_start_byte(&self.value[..self.cursor]));
      return;
    }
    if matches("tui.editor.deleteWordForward") {
      self.kill_to(self.word_end());
      return;
    }
    if matches("tui.editor.deleteToLineStart") {
      self.kill_to(0);
      return;
    }
    if matches("tui.editor.deleteToLineEnd") {
      self.kill_to(self.value.len());
      return;
    }
    if matches("tui.editor.yank") {
      let Some(text) = self.kill_ring.last() else {
        return;
      };
      self.undo_stack.push((self.value.clone(), self.cursor));
      self.value.insert_str(self.cursor, text);
      self.cursor += text.len();
      self.last_action = LastAction::Yank;
      return;
    }
    if matches("tui.editor.yankPop") {
      if self.last_action != LastAction::Yank || self.kill_ring.len() <= 1 {
        return;
      }
      self.push_undo();
      // Prefill can replace the value between yanks. Remove only the
      // previous entry's character count, clamped to the current prefix.
      self.kill_ring.rotate_right(1);
      let previous = &self.kill_ring[0];
      let start = self.value[..self.cursor]
        .char_indices()
        .rev()
        .take(previous.chars().count())
        .last()
        .map_or(self.cursor, |(byte, _)| byte);
      let text = &self.kill_ring[self.kill_ring.len() - 1];
      self.value.replace_range(start..self.cursor, text);
      self.cursor = start + text.len();
      return;
    }
    if matches("tui.editor.cursorLeft") {
      self.last_action = LastAction::None;
      // TS `cursorLeft`: move over one whole grapheme cluster.
      self.cursor = self.previous_boundary().unwrap_or(0);
      return;
    }
    if matches("tui.editor.cursorRight") {
      self.last_action = LastAction::None;
      // TS `cursorRight`: advance over one whole grapheme cluster.
      self.cursor = self.next_boundary().unwrap_or(self.value.len());
      return;
    }
    if matches("tui.editor.cursorLineStart") {
      self.last_action = LastAction::None;
      self.cursor = 0;
      return;
    }
    if matches("tui.editor.cursorLineEnd") {
      self.last_action = LastAction::None;
      self.cursor = self.value.len();
      return;
    }
    if matches("tui.editor.cursorWordLeft") {
      self.last_action = LastAction::None;
      self.cursor = word_start_byte(&self.value[..self.cursor]);
      return;
    }
    if matches("tui.editor.cursorWordRight") {
      self.last_action = LastAction::None;
      self.cursor = self.word_end();
      return;
    }
    if let Some(character) =
      crate::editor::decode_printable(key).and_then(|text| text.chars().next())
    {
      self.push_type_undo(character);
      self.value.insert(self.cursor, character);
      self.cursor += character.len_utf8();
    }
  }

  /// A whole-word paste (bracketed paste, newlines stripped like TS).
  /// Control bytes never reach the value -- the editor's `handle_paste`
  /// filters them -- so an ESC/OSC sequence riding a paste cannot be
  /// stored in the query and re-emitted to the terminal on the next
  /// render of the field.
  pub(crate) fn paste(&mut self, text: &str) {
    let mut clean = text.replace(['\r', '\n'], "");
    clean = clean.replace('\t', "    ");
    clean = clean.chars().filter(|c| !c.is_control()).collect();
    if clean.is_empty() {
      return;
    }
    self.last_action = LastAction::None;
    self.push_undo();
    self.value.insert_str(self.cursor, &clean);
    self.cursor += clean.len();
  }

  fn push_type_undo(&mut self, character: char) {
    if crate::width::is_whitespace_char(character) || self.last_action != LastAction::TypeWord {
      self.push_undo();
    }
    self.last_action = LastAction::TypeWord;
  }

  fn previous_boundary(&self) -> Option<usize> {
    self
      .value
      .grapheme_indices(true)
      .rev()
      .find(|(start, _)| *start < self.cursor)
      .map(|(start, _)| start)
  }

  fn following(&self) -> impl Iterator<Item = (usize, &str)> {
    self
      .value
      .grapheme_indices(true)
      .map(|(start, cluster)| (start + cluster.len(), cluster))
      .skip_while(|(end, _)| *end <= self.cursor)
  }

  fn next_boundary(&self) -> Option<usize> {
    self.following().next().map(|(end, _)| end)
  }

  fn word_end(&self) -> usize {
    word_boundary(self.following(), self.cursor)
  }
}

/// Both directions skip whitespace then consume one punctuation or word run.
/// Each cluster carries its far byte boundary in the direction of travel.
fn word_boundary<'a>(clusters: impl Iterator<Item = (usize, &'a str)>, mut edge: usize) -> usize {
  let mut clusters = clusters.peekable();
  while let Some((next, _)) = clusters.next_if(|(_, text)| text.chars().any(is_whitespace_char)) {
    edge = next;
  }
  let Some((mut edge, first)) = clusters.next() else {
    return edge;
  };
  let punctuation = first.chars().any(is_punctuation_char);
  for (next, text) in clusters {
    if text.chars().any(is_punctuation_char) != punctuation
      || (!punctuation && text.chars().any(is_whitespace_char))
    {
      break;
    }
    edge = next;
  }
  edge
}

/// The word walk TS `moveWordBackwards` runs on a before-cursor slice:
/// the byte index where the run in front of the trailing whitespace
/// starts, the last grapheme's class deciding whether the run is
/// punctuation or word characters. The slice is segmented standalone,
/// exactly like the TS original, so the run starts at the grapheme that
/// ends the slice; an all-whitespace slice walks to 0. Shared by the
/// search input's cursor walk and the plain-string word deletes that
/// hold the caret at the slice's end.
pub(crate) fn word_start_byte(text: &str) -> usize {
  word_boundary(text.grapheme_indices(true).rev(), text.len())
}

#[cfg(test)]
#[path = "search_input_tests.rs"]
mod tests;
