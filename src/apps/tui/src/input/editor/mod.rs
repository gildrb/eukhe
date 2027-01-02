use crate::input::autocomplete::SlashCommandEntry;
use crate::input::keybindings::KeybindingsManager;
use crate::render::width::is_whitespace_char;
use std::collections::HashMap;

use text_utils::{char_at, split_at_char};
use wrap::{parse_paste_marker, segment_with_markers};

#[cfg(test)]
mod argument_key_tests;
mod autocomplete;
mod click;
mod input;
mod kill_ring;
mod layout;
mod motion;
#[cfg(test)]
mod paste_tests;
#[cfg(test)]
mod path_key_tests;
mod prediction;
mod selection;
#[cfg(test)]
mod table_rebuild_tests;
mod text_ops;
mod text_utils;
mod vim;
mod wrap;

pub use kill_ring::KillRing;
pub(crate) use text_utils::decode_printable;
pub use text_utils::normalize_text;
pub use wrap::{is_atomic_marker, word_wrap_line, LayoutLine, Segment, TextChunk, VisualLine};

pub const MAX_HISTORY: usize = 100;
const LARGE_PASTE_LINES: usize = 10;
const LARGE_PASTE_CHARS: usize = 1000;

fn char_byte(s: &str, char_idx: usize) -> usize {
  s.char_indices()
    .nth(char_idx)
    .map_or(s.len(), |(index, _)| index)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LastAction {
  Kill,
  Yank,
  TypeWord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumpDirection {
  Forward,
  Backward,
}

#[derive(Debug, Clone)]
struct EditorSnapshot {
  lines: Vec<String>,
  cursor_line: usize,
  cursor_col: usize,
  pastes: HashMap<usize, String>,
  paste_counter: usize,
  selection_anchor: Option<(usize, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteDisposition {
  Inline,
  Marker { id: usize },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditorPasteSnapshot {
  pub pastes: Vec<(usize, String)>,
  pub paste_counter: usize,
}

#[derive(Debug, Clone)]
pub enum EditorEvent {
  Changed(String),
  Submitted(String),
  AutocompleteToggled(bool),
  ClipboardWrite(String),
}

pub struct Editor {
  pub lines: Vec<String>,
  pub cursor_line: usize,
  pub cursor_col: usize,

  pastes: HashMap<usize, String>,
  paste_counter: usize,
  history: Vec<String>,
  history_index: isize,
  kill_ring: KillRing,
  undo_stack: Vec<EditorSnapshot>,
  redo_stack: Vec<EditorSnapshot>,
  selection_anchor: Option<(usize, usize)>,
  last_action: Option<LastAction>,
  jump_mode: Option<JumpDirection>,
  preferred_visual_col: Option<usize>,
  snapped_from_cursor_col: Option<usize>,
  last_width: usize,
  scroll_offset: usize,
  pub disable_submit: bool,
  keybindings: KeybindingsManager,
  terminal_rows: u16,
  vim: vim::VimState,

  autocomplete_provider: Option<crate::input::autocomplete::CombinedAutocompleteProvider>,
  autocomplete: Option<crate::input::autocomplete::AutocompleteState>,
  pending_autocomplete: Option<PendingAutocomplete>,
  autocomplete_search: Option<AutocompleteSearch>,
  path_hint: Option<(String, String)>,
  predictions: Option<prediction::Predictions>,
  events: Vec<EditorEvent>,
}

#[derive(Debug)]
struct AutocompleteSearch {
  search: crate::input::autocomplete::FileSearch,
  request: PendingAutocomplete,
  lines: Vec<String>,
  cursor_line: usize,
  cursor_col: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PendingAutocomplete {
  pub force: bool,
  pub explicit_tab: bool,
}

impl Default for Editor {
  fn default() -> Self {
    Self::new()
  }
}

impl Editor {
  #[must_use]
  pub fn new() -> Self {
    Self {
      lines: vec![String::new()],
      cursor_line: 0,
      cursor_col: 0,
      pastes: HashMap::new(),
      paste_counter: 0,
      history: Vec::new(),
      history_index: -1,
      kill_ring: KillRing::default(),
      undo_stack: Vec::new(),
      redo_stack: Vec::new(),
      selection_anchor: None,
      last_action: None,
      jump_mode: None,
      preferred_visual_col: None,
      snapped_from_cursor_col: None,
      last_width: 80,
      scroll_offset: 0,
      disable_submit: false,
      keybindings: KeybindingsManager::new(),
      terminal_rows: 24,
      vim: vim::VimState::default(),
      autocomplete_provider: Some(
        crate::input::autocomplete::CombinedAutocompleteProvider::from_registry(
          std::env::current_dir().unwrap_or_default(),
        ),
      ),
      autocomplete: None,
      pending_autocomplete: None,
      autocomplete_search: None,
      path_hint: None,
      predictions: None,
      events: Vec::new(),
    }
  }

  pub fn set_keybindings(&mut self, kb: KeybindingsManager) {
    self.keybindings = kb;
  }

  #[must_use]
  pub fn keybindings(&self) -> &KeybindingsManager {
    &self.keybindings
  }

  pub fn set_terminal_rows(&mut self, rows: u16) {
    self.terminal_rows = rows;
  }

  pub fn set_autocomplete_provider(
    &mut self,
    provider: crate::input::autocomplete::CombinedAutocompleteProvider,
  ) {
    self.cancel_autocomplete();
    self.autocomplete_provider = Some(provider);
  }

  pub fn clear_autocomplete_provider(&mut self) {
    self.cancel_autocomplete();
    self.autocomplete_provider = None;
  }

  #[must_use]
  pub fn autocomplete_state(&self) -> Option<&crate::input::autocomplete::AutocompleteState> {
    self.autocomplete.as_ref()
  }

  /// Replace the autocomplete provider's hidden-command set (the
  /// `/tier fast` model-eligibility filter; TS recomputes the command list
  /// per render).
  pub fn set_autocomplete_hidden_commands(&mut self, hidden: std::collections::HashSet<String>) {
    if let Some(provider) = self.autocomplete_provider.as_mut() {
      provider.set_hidden_commands(hidden);
    }
  }

  pub fn set_autocomplete_argument_completions(
    &mut self,
    path: &'static str,
    items: Vec<crate::input::autocomplete::CompletionItem>,
  ) {
    let changed = self
      .autocomplete_provider
      .as_mut()
      .is_some_and(|provider| provider.set_argument_completions(path, items));
    if changed {
      self.refresh_open_slash_menu();
    }
  }

  pub fn set_autocomplete_live_values(
    &mut self,
    source: eukhe_types::slash_arguments::LiveValues,
    items: Vec<crate::input::autocomplete::CompletionItem>,
  ) {
    if let Some(provider) = self.autocomplete_provider.as_mut() {
      provider.set_live_values(source, items);
    }
    self.refresh_open_slash_menu();
  }

  #[must_use]
  pub fn command_table(&self) -> Option<&crate::input::command_paths::CommandTable> {
    self
      .autocomplete_provider
      .as_ref()
      .map(crate::input::autocomplete::CombinedAutocompleteProvider::command_table)
  }

  pub fn set_autocomplete_skill_commands(&mut self, skills: Vec<SlashCommandEntry>) {
    if let Some(provider) = self.autocomplete_provider.as_mut() {
      provider.set_skill_commands(skills);
    }
    self.refresh_open_slash_menu();
  }

  pub fn set_autocomplete_agent_mentions(
    &mut self,
    items: Vec<crate::input::autocomplete::CompletionItem>,
  ) {
    if let Some(provider) = self.autocomplete_provider.as_mut() {
      provider.set_agent_mentions(items);
    }
  }

  #[must_use]
  pub fn is_showing_autocomplete(&self) -> bool {
    self.autocomplete.is_some()
  }

  #[must_use]
  pub fn has_pending_autocomplete(&self) -> bool {
    self.pending_autocomplete.is_some() || self.autocomplete_search.is_some()
  }

  pub fn take_events(&mut self) -> Vec<EditorEvent> {
    std::mem::take(&mut self.events)
  }

  fn emit(&mut self, ev: EditorEvent) {
    if let (Some(predictions), EditorEvent::Changed(draft)) = (&mut self.predictions, &ev) {
      predictions.update(draft, &self.history);
    }
    self.events.push(ev);
  }

  fn segment(&self, text: &str) -> Vec<Segment> {
    segment_with_markers(text, &|id| self.pastes.contains_key(&id))
  }

  #[must_use]
  pub fn get_text(&self) -> String {
    self.lines.join("\n")
  }

  #[must_use]
  pub fn get_expanded_text(&self) -> String {
    self.expand_paste_markers(&self.lines.join("\n"))
  }

  fn expand_paste_markers(&self, text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(idx) = rest.find("[paste #") {
      result.push_str(&rest[..idx]);
      let candidate = &rest[idx..];
      if let Some((id, len)) = parse_paste_marker(candidate) {
        if let Some(content) = self.pastes.get(&id) {
          result.push_str(content);
        } else {
          result.push_str(&candidate[..len]);
        }
        rest = &candidate[len..];
      } else {
        let skip = candidate.find(']').map_or(candidate.len(), |p| p + 1);
        result.push_str(&candidate[..skip]);
        rest = &candidate[skip..];
      }
    }
    result.push_str(rest);
    result
  }

  #[must_use]
  pub fn get_lines(&self) -> Vec<String> {
    self.lines.clone()
  }

  #[must_use]
  pub fn get_cursor(&self) -> (usize, usize) {
    (self.cursor_line, self.cursor_col)
  }

  #[cfg(test)]
  pub(crate) fn set_cursor_for_tests(&mut self, line: usize, col: usize) {
    self.cursor_line = line;
    self.set_cursor_col(col);
  }

  #[must_use]
  pub fn bash_prompt_prefix(&self) -> Option<&'static str> {
    self
      .lines
      .first()
      .and_then(|line| crate::input::bash_bang::bash_prompt_info(line))
      .map(|(prefix, _)| prefix)
  }

  #[must_use]
  pub fn line_start_col(&self, line_index: usize) -> usize {
    if line_index != 0 {
      return 0;
    }
    self
      .lines
      .first()
      .and_then(|line| crate::input::bash_bang::bash_prompt_info(line))
      .map_or(0, |(_, hidden)| hidden)
  }

  #[must_use]
  pub fn is_cursor_at_end(&self) -> bool {
    let last = self.lines.len() - 1;
    self.cursor_line == last && self.cursor_col == self.lines[last].chars().count()
  }

  #[must_use]
  pub fn get_paste_snapshot(&self) -> EditorPasteSnapshot {
    let mut pastes: Vec<(usize, String)> =
      self.pastes.iter().map(|(k, v)| (*k, v.clone())).collect();
    pastes.sort();
    EditorPasteSnapshot {
      pastes,
      paste_counter: self.paste_counter,
    }
  }

  pub fn restore_paste_snapshot(&mut self, snapshot: EditorPasteSnapshot) {
    self.pastes = snapshot.pastes.into_iter().collect();
    self.paste_counter = snapshot.paste_counter;
  }

  pub fn set_text(&mut self, text: &str) {
    self.cancel_autocomplete();
    self.last_action = None;
    self.history_index = -1;
    let normalized = normalize_text(text);
    if normalized.is_empty() {
      self.clear_prediction();
    }
    if self.get_text() != normalized {
      self.push_undo_snapshot();
    }
    self.set_text_internal(&normalized);
  }

  fn set_text_internal(&mut self, text: &str) {
    self.lines = text.split('\n').map(str::to_string).collect();
    self.move_to_doc_end();
    self.scroll_offset = 0;
    self.selection_anchor = None;
    self.emit(EditorEvent::Changed(self.get_text()));
  }

  pub fn insert_text_at_cursor(&mut self, text: &str) {
    if text.is_empty() {
      return;
    }
    self.cancel_autocomplete();
    self.selection_anchor = None;
    self.push_undo_snapshot();
    self.last_action = None;
    self.history_index = -1;
    self.insert_text_at_cursor_internal(&normalize_text(text));
  }

  pub fn add_to_history(&mut self, text: &str) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
      return;
    }
    if self.history.first().is_some_and(|last| last == trimmed) {
      return;
    }
    self.history.insert(0, trimmed.to_string());
    let expired = if self.history.len() > MAX_HISTORY {
      self.history.pop()
    } else {
      None
    };
    if let Some(predictions) = &mut self.predictions {
      predictions.remember(trimmed, expired.as_deref());
    }
    if self.predictions.is_some() && !self.is_empty() {
      self.refresh_prediction();
    }
  }

  #[must_use]
  pub fn get_history(&self) -> &[String] {
    &self.history
  }

  pub fn clear_history(&mut self) {
    self.history.clear();
    self.history_index = -1;
    if let Some(predictions) = &mut self.predictions {
      *predictions = prediction::Predictions::default();
    }
  }

  pub(crate) fn reset_prompt(&mut self) {
    self.events.clear();
    self.cancel_autocomplete();
    self.path_hint = None;
    self.clear_prediction();
    self.undo_stack.clear();
    self.redo_stack.clear();
    self.pastes.clear();
    self.paste_counter = 0;
    self.kill_ring = KillRing::default();
    self.last_action = None;
    self.jump_mode = None;
    self.vim_after_submit();
    self.set_text_internal("");
  }

  #[must_use]
  pub(crate) fn is_empty(&self) -> bool {
    self.lines.len() == 1 && self.lines[0].is_empty()
  }

  fn navigate_history(&mut self, direction: isize) {
    self.last_action = None;
    if self.history.is_empty() {
      return;
    }
    let new_index = self.history_index - direction;
    if new_index < -1 || new_index >= self.history.len() as isize {
      return;
    }
    if self.history_index == -1 && new_index >= 0 {
      self.push_undo_snapshot();
    }
    self.history_index = new_index;
    let idx = self.history_index;
    if idx == -1 {
      self.set_text_internal("");
    } else {
      let text = self.history[idx as usize].clone();
      self.set_text_internal(&text);
    }
  }

  #[must_use]
  pub fn is_history_navigation_active(&self) -> bool {
    self.history_index > -1
  }

  fn push_undo_snapshot(&mut self) {
    self.redo_stack.clear();
    self.undo_stack.push(self.current_snapshot());
  }

  fn current_snapshot(&self) -> EditorSnapshot {
    EditorSnapshot {
      lines: self.lines.clone(),
      cursor_line: self.cursor_line,
      cursor_col: self.cursor_col,
      pastes: self.pastes.clone(),
      paste_counter: self.paste_counter,
      selection_anchor: self.selection_anchor,
    }
  }

  fn apply_snapshot(&mut self, snapshot: EditorSnapshot) {
    self.lines = snapshot.lines;
    self.cursor_line = snapshot.cursor_line;
    self.cursor_col = snapshot.cursor_col;
    self.pastes = snapshot.pastes;
    self.paste_counter = snapshot.paste_counter;
    self.selection_anchor = snapshot.selection_anchor;
    self.last_action = None;
    self.preferred_visual_col = None;
    self.emit(EditorEvent::Changed(self.get_text()));
    self.refresh_autocomplete_after_edit(true);
  }

  fn undo(&mut self) {
    self.history_index = -1;
    let Some(snapshot) = self.undo_stack.pop() else {
      return;
    };
    self.redo_stack.push(self.current_snapshot());
    self.apply_snapshot(snapshot);
  }

  fn redo(&mut self) {
    self.history_index = -1;
    let Some(snapshot) = self.redo_stack.pop() else {
      return;
    };
    self.undo_stack.push(self.current_snapshot());
    self.apply_snapshot(snapshot);
  }

  fn insert_character(&mut self, ch: &str) {
    self.history_index = -1;
    let replacing = self.has_selection();
    if replacing
      || ch.chars().any(is_whitespace_char)
      || self.last_action != Some(LastAction::TypeWord)
    {
      self.push_undo_snapshot();
    }
    self.last_action = Some(LastAction::TypeWord);
    if replacing {
      self.remove_selection();
    }
    let byte = char_byte(&self.lines[self.cursor_line], self.cursor_col);
    self.lines[self.cursor_line].insert_str(byte, ch);
    self.set_cursor_col(self.cursor_col + ch.chars().count());
    self.emit(EditorEvent::Changed(self.get_text()));
    self.maybe_autocomplete_after_insert(ch);
  }

  fn insert_text_at_cursor_internal(&mut self, text: &str) {
    let byte = char_byte(&self.lines[self.cursor_line], self.cursor_col);
    if let Some((first, rest)) = text.split_once('\n') {
      let line = &mut self.lines[self.cursor_line];
      let after = line.split_off(byte);
      line.push_str(first);
      let old_len = self.lines.len();
      let start = self.cursor_line + 1;
      self
        .lines
        .splice(start..start, rest.split('\n').map(str::to_owned));
      self.cursor_line += self.lines.len() - old_len;
      let last = &mut self.lines[self.cursor_line];
      let col = last.chars().count();
      last.push_str(&after);
      self.set_cursor_col(col);
    } else {
      self.lines[self.cursor_line].insert_str(byte, text);
      self.set_cursor_col(self.cursor_col + text.chars().count());
    }
    self.emit(EditorEvent::Changed(self.get_text()));
  }

  fn add_new_line(&mut self) {
    self.cancel_autocomplete();
    self.history_index = -1;
    self.last_action = None;
    self.push_undo_snapshot();
    self.remove_selection();
    let (before, after) = split_at_char(&self.lines[self.cursor_line], self.cursor_col);
    self.lines[self.cursor_line] = before;
    self.lines.insert(self.cursor_line + 1, after);
    self.cursor_line += 1;
    self.set_cursor_col(0);
    self.emit(EditorEvent::Changed(self.get_text()));
  }

  pub fn submit(&mut self) {
    self.submit_value();
  }

  fn submit_value(&mut self) {
    self.cancel_autocomplete();
    self.clear_prediction();
    let expanded = self.expand_paste_markers(&self.lines.join("\n"));
    let result = eukhe_types::slash_commands::SlashCommandRegistry::builtin_cached()
      .submission_text(&expanded)
      .to_owned();
    self.lines = vec![String::new()];
    self.cursor_line = 0;
    self.cursor_col = 0;
    self.pastes.clear();
    self.paste_counter = 0;
    self.history_index = -1;
    self.scroll_offset = 0;
    self.undo_stack.clear();
    self.redo_stack.clear();
    self.selection_anchor = None;
    self.last_action = None;
    self.vim_after_submit();
    self.emit(EditorEvent::Changed(String::new()));
    self.emit(EditorEvent::Submitted(result));
  }

  pub fn handle_paste(&mut self, pasted_text: &str) -> PasteDisposition {
    self.cancel_autocomplete();
    self.history_index = -1;
    self.last_action = None;

    let clean = normalize_text(&text_utils::decode_paste_ctrl_sequences(pasted_text));
    let mut filtered: String = clean
      .chars()
      .filter(|&c| c == '\n' || (c as u32) >= 32)
      .collect();
    if filtered.is_empty() {
      return PasteDisposition::Inline;
    }
    self.push_undo_snapshot();
    self.remove_selection();
    if filtered.starts_with(['/', '~', '.']) {
      let line = &self.lines[self.cursor_line];
      let char_before = char_at(line, self.cursor_col.saturating_sub(1));
      if char_before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
        filtered.insert(0, ' ');
      }
    }
    let line_count = filtered.split('\n').count();
    if line_count > LARGE_PASTE_LINES || filtered.chars().count() > LARGE_PASTE_CHARS {
      self.paste_counter += 1;
      let id = self.paste_counter;
      let marker = if line_count > LARGE_PASTE_LINES {
        format!("[paste #{id} +{line_count} lines]")
      } else {
        format!("[paste #{} {} chars]", id, filtered.chars().count())
      };
      self.pastes.insert(id, filtered);
      self.insert_text_at_cursor_internal(&marker);
      return PasteDisposition::Marker { id };
    }
    self.insert_text_at_cursor_internal(&filtered);
    PasteDisposition::Inline
  }
}

#[cfg(test)]
mod tests;
