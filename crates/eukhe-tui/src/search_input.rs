use unicode_segmentation::UnicodeSegmentation;

use crate::keybindings::KeybindingsManager;
use crate::width::{is_punctuation_char, is_whitespace_char};

#[derive(Debug, Clone)]
pub(crate) struct SearchInput {
  value: String,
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

  #[cfg(test)]
  pub(crate) fn set_value(&mut self, value: &str) {
    self.cursor = crate::prompt_highlight::char_slice(value, 0, self.cursor()).len();
    value.clone_into(&mut self.value);
  }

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
      self.last_action = LastAction::None;
      if let Some(start) = self.previous_boundary() {
        self.push_undo();
        self.value.replace_range(start..self.cursor, "");
        self.cursor = start;
      }
      return;
    }
    if matches("tui.editor.deleteCharForward") {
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
      self.cursor = self.previous_boundary().unwrap_or(0);
      return;
    }
    if matches("tui.editor.cursorRight") {
      self.last_action = LastAction::None;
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

pub(crate) fn word_start_byte(text: &str) -> usize {
  word_boundary(text.grapheme_indices(true).rev(), text.len())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::keybindings::KeybindingsManager;

  fn kb() -> KeybindingsManager {
    KeybindingsManager::new()
  }

  fn typed(text: &str) -> SearchInput {
    let mut input = SearchInput::new();
    for character in text.chars() {
      input.handle_key(&character.to_string(), &kb());
    }
    input
  }

  #[test]
  fn the_space_key_id_types_a_space() {
    let mut input = typed("a");
    input.handle_key("space", &kb());
    input.handle_key("b", &kb());
    assert_eq!(input.value(), "a b");
    assert_eq!(input.cursor(), 3);
    input.handle_key("backspace", &kb());
    assert_eq!(input.value(), "a ");
    input.handle_key("backspace", &kb());
    assert_eq!(input.value(), "a");
  }

  #[test]
  fn paste_rejects_control_bytes() {
    let mut input = typed("a");
    input.paste("\u{1b}]8;;https://evil.example\u{7}b\u{7f}");
    assert_eq!(input.value(), "a]8;;https://evil.exampleb");
    assert!(!input.value().chars().any(char::is_control));
  }

  #[test]
  fn a_control_only_paste_leaves_the_undo_stack_alone() {
    let mut input = typed("ab");
    input.paste("\u{1b}\u{7}");
    assert_eq!(input.value(), "ab");
    input.handle_key("ctrl+-", &kb());
    assert_eq!(input.value(), "", "undo removes the typing, not a no-op");
  }

  #[test]
  fn typing_moves_the_cursor_and_backspace_deletes() {
    let mut input = typed("abc");
    assert_eq!(input.value(), "abc");
    assert_eq!(input.cursor(), 3);
    input.handle_key("backspace", &kb());
    assert_eq!(input.value(), "ab");
    assert_eq!(input.cursor(), 2);
    input.handle_key("delete", &kb());
    assert_eq!(input.value(), "ab");
    input.handle_key("left", &kb());
    input.handle_key("delete", &kb());
    assert_eq!(input.value(), "a");
    assert_eq!(input.cursor(), 1);
  }

  #[test]
  fn undo_restores_the_previous_snapshot() {
    let mut input = typed("model picker");
    input.handle_key("ctrl+-", &kb());
    assert_eq!(input.value(), "model");
    input.handle_key("ctrl+-", &kb());
    assert_eq!(input.value(), "");
  }

  #[test]
  fn word_deletes_push_to_the_kill_ring_and_yank_pastes() {
    let mut input = typed("model picker");
    input.handle_key("ctrl+w", &kb());
    assert_eq!(input.value(), "model ");
    input.handle_key("ctrl+y", &kb());
    assert_eq!(input.value(), "model picker");
  }

  #[test]
  fn consecutive_kills_accumulate_into_one_ring_entry() {
    let mut input = typed("alpha beta gamma");
    input.handle_key("ctrl+w", &kb());
    input.handle_key("ctrl+w", &kb());
    assert_eq!(input.value(), "alpha ");
    input.handle_key("ctrl+u", &kb());
    assert_eq!(input.value(), "");
    input.handle_key("ctrl+y", &kb());
    assert_eq!(input.value(), "alpha beta gamma");
    input.handle_key("alt+y", &kb());
    assert_eq!(input.value(), "alpha beta gamma");
  }

  #[test]
  fn yank_pop_rotates_through_separate_kills() {
    let mut input = typed("alpha beta");
    input.handle_key("ctrl+w", &kb());
    assert_eq!(input.value(), "alpha ");
    input.handle_key("ctrl+a", &kb());
    input.handle_key("ctrl+k", &kb());
    assert_eq!(input.value(), "");
    input.handle_key("ctrl+y", &kb());
    assert_eq!(input.value(), "alpha ");
    input.handle_key("alt+y", &kb());
    assert_eq!(input.value(), "beta");
  }

  #[test]
  fn delete_to_line_start_and_end() {
    let mut input = typed("one two three");
    input.handle_key("home", &kb());
    input.handle_key("ctrl+k", &kb());
    assert_eq!(input.value(), "");
    let mut input = typed("one two three");
    input.handle_key("ctrl+u", &kb());
    assert_eq!(input.value(), "");
    input.handle_key("ctrl+y", &kb());
    assert_eq!(input.value(), "one two three");
  }

  #[test]
  fn cursor_word_walks_stop_at_boundaries() {
    let mut input = typed("mock-1 picker");
    input.handle_key("ctrl+a", &kb());
    input.handle_key("alt+f", &kb());
    assert_eq!(input.cursor(), 4);
    input.handle_key("alt+b", &kb());
    assert_eq!(input.cursor(), 0);
    input.handle_key("ctrl+e", &kb());
    assert_eq!(input.cursor(), 13);
  }

  #[test]
  fn set_value_keeps_the_cursor_inside_the_value() {
    let mut input = SearchInput::new();
    input.set_value("mock");
    assert_eq!(input.value(), "mock");
    assert_eq!(input.cursor(), 0);
  }

  #[test]
  fn prefill_places_the_caret_at_the_end() {
    let mut input = SearchInput::new();
    input.prefill("gp");
    assert_eq!(input.value(), "gp");
    assert_eq!(input.cursor(), 2);
    input.handle_key("t", &kb());
    assert_eq!(input.value(), "gpt");
    assert_eq!(input.cursor(), 3);
    input.handle_key("backspace", &kb());
    assert_eq!(input.value(), "gp");
  }

  #[test]
  fn paste_strips_newlines_and_expands_tabs() {
    let mut input = typed("mo");
    input.paste("ck\t1\n2");
    assert_eq!(input.value(), "mock    12");
  }

  #[test]
  fn backspace_deletes_whole_grapheme_clusters() {
    let mut input = typed("cafe\u{301}");
    assert_eq!(input.value(), "cafe\u{301}");
    input.handle_key("backspace", &kb());
    assert_eq!(input.value(), "caf");
    let mut emoji = typed("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}x");
    emoji.handle_key("backspace", &kb());
    assert_eq!(
      emoji.value(),
      "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}"
    );
    emoji.handle_key("backspace", &kb());
    assert_eq!(emoji.value(), "");
  }

  #[test]
  fn forward_delete_removes_whole_clusters() {
    let mut input = SearchInput::new();
    input.set_value("a\u{301}b");
    input.handle_key("home", &kb());
    input.handle_key("delete", &kb());
    assert_eq!(input.value(), "b");
  }

  #[test]
  fn cursor_motion_steps_whole_clusters() {
    let mut input = SearchInput::new();
    input.set_value("ab\u{1f600}cd");
    input.handle_key("end", &kb());
    assert_eq!(input.cursor(), input.value().chars().count());
    input.handle_key("left", &kb());
    input.handle_key("left", &kb());
    assert_eq!(input.cursor(), 3);
    input.handle_key("right", &kb());
    assert_eq!(input.cursor(), 4);
  }

  #[test]
  fn word_motion_walks_graphemes() {
    let mut input = SearchInput::new();
    input.set_value("wo\u{301}rd\u{1f600}  next");
    input.handle_key("home", &kb());
    input.handle_key("ctrl+right", &kb());
    assert_eq!(
      input
        .value()
        .chars()
        .take(input.cursor())
        .collect::<String>(),
      "wo\u{301}rd\u{1f600}"
    );
    input.handle_key("ctrl+right", &kb());
    assert_eq!(
      input
        .value()
        .chars()
        .take(input.cursor())
        .collect::<String>(),
      "wo\u{301}rd\u{1f600}  next"
    );
    input.handle_key("ctrl+left", &kb());
    assert_eq!(
      input
        .value()
        .chars()
        .skip(input.cursor())
        .collect::<String>(),
      "next"
    );
    input.handle_key("ctrl+left", &kb());
    assert_eq!(input.cursor(), 0);
  }

  #[test]
  fn word_delete_kills_whole_clusters() {
    let mut input = SearchInput::new();
    input.set_value("cafe\u{301} done");
    input.handle_key("end", &kb());
    input.handle_key("ctrl+w", &kb());
    assert_eq!(input.value(), "cafe\u{301} ");
    input.handle_key("ctrl+y", &kb());
    assert_eq!(input.value(), "cafe\u{301} done");
  }

  #[test]
  fn word_back_classifies_the_grapheme_at_the_cursor() {
    let mut input = typed("abc!");
    input.handle_key("ctrl+left", &kb());
    assert_eq!(input.cursor(), 3);
    input.handle_key("ctrl+left", &kb());
    assert_eq!(input.cursor(), 0);

    let mut bangs = typed("abc!!");
    bangs.handle_key("ctrl+w", &kb());
    assert_eq!(bangs.value(), "abc");
    assert_eq!(bangs.cursor(), 3);
    bangs.handle_key("ctrl+w", &kb());
    assert_eq!(bangs.value(), "");
    assert_eq!(bangs.cursor(), 0);

    let mut spaced = typed("   x");
    spaced.handle_key("ctrl+left", &kb());
    assert_eq!(spaced.cursor(), 3);

    let mut emoji = typed("ab\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}");
    emoji.handle_key("ctrl+left", &kb());
    assert_eq!(emoji.cursor(), 0);
  }

  #[test]
  fn mid_cluster_cursor_walks_the_before_cursor_slice() {
    let mut input = SearchInput::new();
    input.paste("\u{301}");
    input.handle_key("home", &kb());
    input.handle_key("e", &kb());
    assert_eq!(input.value(), "e\u{301}");
    assert_eq!(input.cursor(), 1);
    input.handle_key("backspace", &kb());
    assert_eq!(input.value(), "\u{301}");
    assert_eq!(input.cursor(), 0);

    let mut word = SearchInput::new();
    word.paste("\u{301}");
    word.handle_key("home", &kb());
    word.handle_key("e", &kb());
    word.handle_key("ctrl+w", &kb());
    assert_eq!(word.value(), "\u{301}");
    assert_eq!(word.cursor(), 0);
  }
}
