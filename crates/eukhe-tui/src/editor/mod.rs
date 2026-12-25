use crate::autocomplete::SlashCommandEntry;
use crate::keybindings::KeybindingsManager;
use crate::width::is_whitespace_char;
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
mod wrap;

pub use kill_ring::KillRing;
pub(crate) use text_utils::decode_printable;
pub use text_utils::normalize_text;
pub use wrap::{is_atomic_marker, word_wrap_line, LayoutLine, Segment, TextChunk, VisualLine};

pub const MAX_HISTORY: usize = 100;
/// Large paste threshold from TS: >10 lines or >1000 chars becomes a marker.
const LARGE_PASTE_LINES: usize = 10;
const LARGE_PASTE_CHARS: usize = 1000;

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
  /// Paste applied inline (content merged into the buffer).
  Inline,
  /// Large paste stored as an atomic `[paste #N ...]` marker.
  Marker { id: usize },
}

/// The collapsed-paste registry of an editor (TS `EditorPasteSnapshot`):
/// the id/content map behind `[paste #N ...]` markers plus the id
/// counter, so a draft moved to another editor still expands and keeps
/// its markers atomic.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditorPasteSnapshot {
  pub pastes: Vec<(usize, String)>,
  pub paste_counter: usize,
}

/// Events produced by the editor for the host app.
#[derive(Debug, Clone)]
pub enum EditorEvent {
  Changed(String),
  Submitted(String),
  /// Autocomplete overlay visibility changed.
  AutocompleteToggled(bool),
  /// A selection cut/copy asks the host to write `text` to the system
  /// clipboard (the kill ring already holds it; the OSC 52/platform
  /// copy chain lives with the host, which owns the terminal).
  ClipboardWrite(String),
}

/// The multi-line editor.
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
  /// The selection anchor (TS has no editor selection; this is the
  /// prompt-editor-keybinds forward feature -- the selection spans the
  /// anchor to the cursor). `None` = no selection.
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

  // Autocomplete
  autocomplete_provider: Option<crate::autocomplete::CombinedAutocompleteProvider>,
  autocomplete: Option<crate::autocomplete::AutocompleteState>,
  /// A suggestion request waiting to materialize (TS `getSuggestions` is
  /// async: the dropdown opens after the keystroke batch, so a typed
  /// command plus Enter in one burst submits as typed instead of hitting
  /// the dropdown's confirm arm). The host loop materializes it once the
  /// input queue drains.
  pending_autocomplete: Option<PendingAutocomplete>,
  /// The in-flight `@` file search with the editor state it answers
  /// (TS `isAutocompleteRequestCurrent`): a result that lands after the
  /// lines or cursor moved is dropped, never applied.
  autocomplete_search: Option<AutocompleteSearch>,
  /// The ghost hint of a slash command a Tab or Enter completed (the
  /// usage of its path), with the text it belongs to: it shows only
  /// while the editor still holds that text.
  path_hint: Option<(String, String)>,
  predictions: Option<prediction::Predictions>,
  events: Vec<EditorEvent>,
}

/// A background `@` file search (the provider's async lookup) plus the
/// request and editor state it must still match to apply its result.
#[derive(Debug)]
struct AutocompleteSearch {
  search: crate::autocomplete::FileSearch,
  request: PendingAutocomplete,
  lines: Vec<String>,
  cursor_line: usize,
  cursor_col: usize,
}

/// A deferred suggestion request (TS `requestAutocomplete` -> async
/// `getSuggestions` resolution).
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
      autocomplete_provider: Some(
        crate::autocomplete::CombinedAutocompleteProvider::from_registry(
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

  /// Terminal height, used for editor scroll window sizing.
  pub fn set_terminal_rows(&mut self, rows: u16) {
    self.terminal_rows = rows;
  }

  pub fn set_autocomplete_provider(
    &mut self,
    provider: crate::autocomplete::CombinedAutocompleteProvider,
  ) {
    self.cancel_autocomplete();
    self.autocomplete_provider = Some(provider);
  }

  /// Drop the installed autocomplete provider (TS `setAutocompleteProvider(undefined)`):
  /// an editor that must not complete (`Editor::new()` installs the
  /// builtin registry by default) answers nothing.
  pub fn clear_autocomplete_provider(&mut self) {
    self.cancel_autocomplete();
    self.autocomplete_provider = None;
  }

  #[must_use]
  pub fn autocomplete_state(&self) -> Option<&crate::autocomplete::AutocompleteState> {
    self.autocomplete.as_ref()
  }

  /// Replace the autocomplete provider's hidden-command set (the
  /// `/fast` model-eligibility filter; TS recomputes the command list
  /// per render).
  pub fn set_autocomplete_hidden_commands(&mut self, hidden: std::collections::HashSet<String>) {
    if let Some(provider) = self.autocomplete_provider.as_mut() {
      provider.set_hidden_commands(hidden);
    }
  }

  /// Replace the argument completions below one command path on the
  /// installed provider (TS `command.getArgumentCompletions`, e.g. the
  /// `/tier` tier choices). A change rebuilds the command table; an
  /// open slash menu reads its rows again from the new table and stays
  /// open (`refresh_open_slash_menu`).
  pub fn set_autocomplete_argument_completions(
    &mut self,
    path: &'static str,
    items: Vec<crate::autocomplete::CompletionItem>,
  ) {
    let changed = self
      .autocomplete_provider
      .as_mut()
      .is_some_and(|provider| provider.set_argument_completions(path, items));
    if changed {
      self.refresh_open_slash_menu();
    }
  }

  /// Replace the live values of one argument source on the installed
  /// provider (the open effects' ids `/effects ran` completes); an open
  /// argument menu reads its rows again.
  pub fn set_autocomplete_live_values(
    &mut self,
    source: eukhe_types::slash_arguments::LiveValues,
    items: Vec<crate::autocomplete::CompletionItem>,
  ) {
    if let Some(provider) = self.autocomplete_provider.as_mut() {
      provider.set_live_values(source, items);
    }
    self.refresh_open_slash_menu();
  }

  /// The slash-command table of the installed provider
  /// (`command_paths`): the dispatch resolves submitted commands with
  /// the same table the menus and keys read.
  #[must_use]
  pub fn command_table(&self) -> Option<&crate::command_paths::CommandTable> {
    self
      .autocomplete_provider
      .as_ref()
      .map(crate::autocomplete::CombinedAutocompleteProvider::command_table)
  }

  /// Replace the provider's `skill:` commands (TS
  /// `setupAutocompleteProvider` rebuilds the command list with the
  /// session's skills; this port swaps the list on the installed
  /// provider). The catalog lands whenever its fetch answers, so a
  /// menu may be open by then: it stays open and reads its rows again
  /// from the new catalog (`refresh_open_slash_menu`). A PARKED
  /// request stays too: the host loop materializes it against the new
  /// provider, so a `/` typed while the catalog refresh was still in
  /// flight still opens its menu (Cursor thread: the swap must not eat
  /// the parked request).
  pub fn set_autocomplete_skill_commands(&mut self, skills: Vec<SlashCommandEntry>) {
    if let Some(provider) = self.autocomplete_provider.as_mut() {
      provider.set_skill_commands(skills);
    }
    self.refresh_open_slash_menu();
  }

  /// Replace the provider's agent-family `@name` completions. An open
  /// menu keeps its rows (the roster pushes often; the next keystroke
  /// re-queries against the new list).
  pub fn set_autocomplete_agent_mentions(
    &mut self,
    items: Vec<crate::autocomplete::CompletionItem>,
  ) {
    if let Some(provider) = self.autocomplete_provider.as_mut() {
      provider.set_agent_mentions(items);
    }
  }

  #[must_use]
  pub fn is_showing_autocomplete(&self) -> bool {
    self.autocomplete.is_some()
  }

  /// Whether a completion request is parked or a background `@`
  /// search is running: a menu may open, so the guards that close it
  /// (Esc) treat this like an open menu.
  #[must_use]
  pub fn has_pending_autocomplete(&self) -> bool {
    self.pending_autocomplete.is_some() || self.autocomplete_search.is_some()
  }

  /// Drain pending editor events (change/submit) for the host loop.
  pub fn take_events(&mut self) -> Vec<EditorEvent> {
    std::mem::take(&mut self.events)
  }

  fn emit(&mut self, ev: EditorEvent) {
    if let (Some(predictions), EditorEvent::Changed(draft)) = (&mut self.predictions, &ev) {
      predictions.update(draft, &self.history);
    }
    self.events.push(ev);
  }

  // ---- state helpers -------------------------------------------------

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
          // Well-formed but unregistered: keep it literal.
          result.push_str(&candidate[..len]);
        }
        rest = &candidate[len..];
      } else {
        // Malformed marker head: keep up to the next `]` (or the
        // rest when none remains) so the scan still progresses.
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

  /// Test-only direct cursor placement: the runtime paths position the
  /// cursor only through the motions, but the model tests need to start
  /// from an arbitrary position.
  #[cfg(test)]
  pub(crate) fn set_cursor_for_tests(&mut self, line: usize, col: usize) {
    self.cursor_line = line;
    self.set_cursor_col(col);
  }

  /// The prompt prefix the first line renders in place of its leading
  /// `!`/`!!` (TS `CustomEditor.getPromptPrefix`): `! ` / `!! ` when the
  /// first line opens a bang command, `None` for the default `> `.
  #[must_use]
  pub fn bash_prompt_prefix(&self) -> Option<&'static str> {
    self
      .lines
      .first()
      .and_then(|line| crate::bash_bang::bash_prompt_info(line))
      .map(|(prefix, _)| prefix)
  }

  /// The hidden text prefix length of one line (TS
  /// `getHiddenTextPrefixLength`): the bang prefix the prompt renders
  /// in place of on line 0, zero everywhere else. The cursor cannot
  /// move into it and edits treat it as the line's start.
  #[must_use]
  pub fn line_start_col(&self, line_index: usize) -> usize {
    if line_index != 0 {
      return 0;
    }
    self
      .lines
      .first()
      .and_then(|line| crate::bash_bang::bash_prompt_info(line))
      .map_or(0, |(_, hidden)| hidden)
  }

  /// The cursor sits at the end of the last logical line (TS
  /// `CustomEditor.isCursorAtEnd`): the position from which the
  /// move-below-prompt hook can hand the focus to the surface below the
  /// editor (the subagent summary line).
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
      self.set_prediction(None);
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
    // A whole-text replacement has no spanning selection left.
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

  /// History browsing holds the editor (TS `isHistoryNavigationActive`):
  /// the state that parks the move-below-prompt hand-off.
  #[must_use]
  pub fn is_history_navigation_active(&self) -> bool {
    self.history_index > -1
  }

  // ---- undo / kill ring -----------------------------------------------

  fn push_undo_snapshot(&mut self) {
    // A new edit invalidates the redo history (standard editor
    // semantics; the TS product has no redo at all).
    self.redo_stack.clear();
    self.undo_stack.push(self.current_snapshot());
  }

  /// The undoable state of the editor right now.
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

  /// Redo the last undone edit (standard editor semantics; no TS
  /// counterpart -- the TS editor has no redo). Each undone edit lands
  /// on the redo stack, and any new edit clears it.
  fn redo(&mut self) {
    self.history_index = -1;
    let Some(snapshot) = self.redo_stack.pop() else {
      return;
    };
    self.undo_stack.push(self.current_snapshot());
    self.apply_snapshot(snapshot);
  }

  // ---- text mutation ---------------------------------------------------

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
    let (before, after) = split_at_char(&self.lines[self.cursor_line], self.cursor_col);
    self.lines[self.cursor_line] = format!("{before}{ch}{after}");
    self.set_cursor_col(self.cursor_col + ch.chars().count());
    self.emit(EditorEvent::Changed(self.get_text()));
    self.maybe_autocomplete_after_insert(ch);
  }

  /// Insert already normalized text. Yank keeps the ring's literal bytes.
  fn insert_text_at_cursor_internal(&mut self, text: &str) {
    let (mut before, after) = split_at_char(&self.lines[self.cursor_line], self.cursor_col);
    if let Some((first, rest)) = text.split_once('\n') {
      before.push_str(first);
      self.lines[self.cursor_line] = before;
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
      before.push_str(text);
      before.push_str(&after);
      self.lines[self.cursor_line] = before;
      self.set_cursor_col(self.cursor_col + text.chars().count());
    }
    self.emit(EditorEvent::Changed(self.get_text()));
  }

  fn add_new_line(&mut self) {
    self.cancel_autocomplete();
    self.history_index = -1;
    self.last_action = None;
    self.push_undo_snapshot();
    // A newline over a selection replaces it (one undo step).
    self.remove_selection();
    let (before, after) = split_at_char(&self.lines[self.cursor_line], self.cursor_col);
    self.lines[self.cursor_line] = before;
    self.lines.insert(self.cursor_line + 1, after);
    self.cursor_line += 1;
    self.set_cursor_col(0);
    self.emit(EditorEvent::Changed(self.get_text()));
  }

  /// Submit the current text outside the Enter key path (the
  /// `app.message.followUp` key): the same clear-and-emit submit.
  pub fn submit(&mut self) {
    self.submit_value();
  }

  fn submit_value(&mut self) {
    self.cancel_autocomplete();
    self.set_prediction(None);
    let result = self
      .expand_paste_markers(&self.lines.join("\n"))
      .trim()
      .to_string();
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
    self.emit(EditorEvent::Changed(String::new()));
    self.emit(EditorEvent::Submitted(result));
  }

  // ---- paste -----------------------------------------------------------

  /// Handle a bracketed-paste payload (port of handlePaste, including the
  /// large-paste marker logic).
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
    // File paths get a leading space when following a word char.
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
#[path = "editor_tests.rs"]
mod tests;
