use std::sync::mpsc::TryRecvError;

use super::text_utils::{char_at, char_prefix, ends_with_symbol_token};
use super::{AutocompleteSearch, Editor, EditorEvent, PendingAutocomplete};
use crate::input::command_paths::PathKey;

impl Editor {
  pub(crate) fn current_slash_command_context(
    &self,
  ) -> Option<crate::input::autocomplete::SlashContext> {
    crate::input::autocomplete::get_slash_command_context(
      &self.lines,
      self.cursor_line,
      self.cursor_col,
    )
  }

  #[must_use]
  pub fn picker_argument_context(&self) -> Option<(String, String)> {
    let context = self.current_slash_command_context()?;
    if context.kind != crate::input::autocomplete::SlashKind::Argument {
      return None;
    }
    if self.lines[self.cursor_line]
      .chars()
      .skip(self.cursor_col)
      .any(|c| !c.is_whitespace())
    {
      return None;
    }
    let later_line_has_text = self
      .lines
      .iter()
      .skip(self.cursor_line + 1)
      .any(|line| line.chars().any(|c| !c.is_whitespace()));
    if later_line_has_text {
      return None;
    }
    context.command_name.map(|name| (name, context.prefix))
  }

  pub(crate) fn is_slash_name_completion_at_prompt_start(&self) -> bool {
    self.autocomplete.as_ref().is_some_and(|state| {
      state.kind == Some(crate::input::autocomplete::SuggestionKind::SlashCommand)
        || state.prefix.starts_with('/')
    }) && self.current_slash_command_context().is_some_and(|context| {
      context.kind == crate::input::autocomplete::SlashKind::Name && context.at_prompt_start
    })
  }

  pub(crate) fn apply_completion(
    &self,
    item: &crate::input::autocomplete::CompletionItem,
    prefix: &str,
  ) -> crate::input::autocomplete::CompletionResult {
    match self.autocomplete_provider.as_ref() {
      Some(provider) => {
        provider.apply_completion(&self.lines, self.cursor_line, self.cursor_col, item, prefix)
      }
      None => crate::input::autocomplete::CompletionResult {
        lines: self.lines.clone(),
        cursor_line: self.cursor_line,
        cursor_col: self.cursor_col,
      },
    }
  }

  pub(crate) fn slash_path(&self) -> Option<(String, String)> {
    crate::input::autocomplete::slash_path_at(&self.lines, self.cursor_line, self.cursor_col)
  }

  pub(crate) fn apply_path_key(&mut self, key: PathKey, place: Option<usize>) -> bool {
    let Some((head, line)) = self.slash_path() else {
      return false;
    };
    let Some(table) = self.command_table() else {
      return false;
    };
    let out = table.key(&line, place, key);
    let landed = format!("{head}{}", out.line);
    let hint = table
      .place(
        &out
          .line
          .split(' ')
          .filter(|word| !word.is_empty())
          .map(str::to_lowercase)
          .collect::<Vec<_>>(),
      )
      .and_then(|place| table.row(place))
      .and_then(|row| row.usage.clone());
    self.cancel_autocomplete();
    if out.line != line {
      self.push_undo_snapshot();
      self.last_action = None;
      self.selection_anchor = None;
      self.lines = vec![landed.clone()];
      self.cursor_line = 0;
      self.set_cursor_col(landed.chars().count());
      self.emit(EditorEvent::Changed(self.get_text()));
    }
    self.path_hint = hint.map(|hint| (landed, hint));
    if out.submit {
      if !self.disable_submit {
        self.submit_value();
      }
      return true;
    }
    if out.open {
      let files = key == PathKey::Tab
        && place.is_none()
        && self
          .current_slash_command_context()
          .is_some_and(|c| c.kind == crate::input::autocomplete::SlashKind::Argument);
      self.request_autocomplete(files, files);
    } else if out.line.ends_with(' ') {
      self.request_autocomplete(false, false);
    }
    true
  }

  #[must_use]
  pub fn ghost_hint(&self) -> Option<String> {
    self.inline_hint().map(std::borrow::Cow::into_owned)
  }

  pub(crate) fn inline_hint(&self) -> Option<std::borrow::Cow<'_, str>> {
    self
      .prediction_hint()
      .map(std::borrow::Cow::Borrowed)
      .or_else(|| self.command_hint().map(std::borrow::Cow::Owned))
  }

  fn command_hint(&self) -> Option<String> {
    self.slash_path()?;
    if let Some(state) = self.autocomplete.as_ref() {
      if !matches!(
        state.kind,
        Some(
          crate::input::autocomplete::SuggestionKind::SlashCommand
            | crate::input::autocomplete::SuggestionKind::Argument
        )
      ) {
        return None;
      }
      let item = state.selected_item()?;
      let typed = state.prefix.strip_prefix('/').unwrap_or(&state.prefix);
      let typed_len = typed.chars().count();
      let rest: String = if item.value.to_lowercase().starts_with(&typed.to_lowercase()) {
        item.value.chars().skip(typed_len).collect()
      } else {
        String::new()
      };
      let hint = match (rest.is_empty(), item.argument_hint) {
        (true, None) => return None,
        (true, Some(usage)) => usage,
        (false, None) => rest,
        (false, Some(usage)) => format!("{rest} {usage}"),
      };
      return Some(hint);
    }
    let (text, hint) = self.path_hint.as_ref()?;
    (*text == self.get_text()).then(|| hint.clone())
  }

  pub(crate) fn handle_tab_completion(&mut self) {
    if self.autocomplete_provider.is_none() || self.lines.iter().all(|line| line.trim().is_empty())
    {
      return;
    }
    if self.apply_path_key(PathKey::Tab, None) {
      return;
    }
    let slash = self
      .current_slash_command_context()
      .is_some_and(|ctx| ctx.kind == crate::input::autocomplete::SlashKind::Name);
    self.request_autocomplete(!slash, true);
  }

  pub(crate) fn maybe_autocomplete_after_insert(&mut self, ch: &str) {
    if self.autocomplete.is_none() {
      let slash_ctx = self.current_slash_command_context();
      let c = ch.chars().next().unwrap_or(' ');
      if c == '/'
        && matches!(&slash_ctx, Some(ctx) if ctx.kind == crate::input::autocomplete::SlashKind::Name)
      {
        self.request_autocomplete(false, false);
      } else if c == ' ' && self.slash_path().is_some() {
        // A space after a command or subcommand opens the menu of
        // its children at once.
        self.request_autocomplete(false, false);
      } else if c == '@' || c == '#' {
        let current_line = &self.lines[self.cursor_line];
        let before = char_prefix(current_line, self.cursor_col);
        let prev = char_at(&before, before.chars().count().saturating_sub(2));
        if before.chars().count() <= 1 || prev == Some(' ') || prev == Some('\t') {
          self.request_autocomplete(false, false);
        }
      } else if c.is_ascii_alphanumeric() || ".-_".contains(c) {
        let current_line = &self.lines[self.cursor_line];
        let before = char_prefix(current_line, self.cursor_col);
        if slash_ctx.is_some() || ends_with_symbol_token(&before) {
          self.request_autocomplete(false, false);
        }
      }
    } else {
      self.refresh_autocomplete_after_edit(false);
    }
  }

  pub(crate) fn request_autocomplete(&mut self, force: bool, explicit_tab: bool) {
    if self.autocomplete_provider.is_none() {
      return;
    }
    if force
      && !crate::input::autocomplete::should_trigger_file_completion(
        &self.lines,
        self.cursor_line,
        self.cursor_col,
      )
    {
      return;
    }
    self.autocomplete_search = None;
    self.pending_autocomplete = Some(PendingAutocomplete {
      force,
      explicit_tab,
    });
  }

  pub fn materialize_autocomplete(&mut self) {
    if let Some(pending) = self.pending_autocomplete.take() {
      self.run_autocomplete_request(pending);
      return;
    }
    let Some(active) = self.autocomplete_search.take() else {
      return;
    };
    if self.lines != active.lines
      || self.cursor_line != active.cursor_line
      || self.cursor_col != active.cursor_col
    {
      return;
    }
    let result = match active.search.results.try_recv() {
      Ok(result) => result,
      Err(TryRecvError::Empty) => {
        self.autocomplete_search = Some(active);
        return;
      }
      Err(TryRecvError::Disconnected) => None,
    };
    self.apply_suggestions(result, active.request);
  }

  fn run_autocomplete_request(&mut self, request: PendingAutocomplete) {
    let Some(provider) = self.autocomplete_provider.as_ref() else {
      return;
    };
    match provider.get_suggestions(
      &self.lines,
      self.cursor_line,
      self.cursor_col,
      request.force,
    ) {
      Some(crate::input::autocomplete::SuggestionLookup::Searching(search)) => {
        self.autocomplete_search = Some(AutocompleteSearch {
          search,
          request,
          lines: self.lines.clone(),
          cursor_line: self.cursor_line,
          cursor_col: self.cursor_col,
        });
      }
      Some(crate::input::autocomplete::SuggestionLookup::Ready(suggestions)) => {
        if let Some(hint) = suggestions.hint.clone() {
          self.path_hint = Some((self.get_text(), hint));
        }
        self.apply_suggestions(Some(suggestions), request);
      }
      None => self.apply_suggestions(None, request),
    }
  }

  fn apply_suggestions(
    &mut self,
    suggestions: Option<crate::input::autocomplete::Suggestions>,
    request: PendingAutocomplete,
  ) {
    let Some(suggestions) = suggestions.filter(|rows| !rows.items.is_empty()) else {
      self.cancel_autocomplete();
      return;
    };
    if request.force && request.explicit_tab && suggestions.items.len() == 1 {
      self.push_undo_snapshot();
      self.last_action = None;
      let result = self.apply_completion(&suggestions.items[0], &suggestions.prefix);
      self.lines = result.lines;
      self.cursor_line = result.cursor_line;
      self.set_cursor_col(result.cursor_col);
      self.emit(EditorEvent::Changed(self.get_text()));
      if suggestions.kind == Some(crate::input::autocomplete::SuggestionKind::Argument) {
        self.request_autocomplete(false, false);
      }
      return;
    }
    let state = menu_with_best_match(suggestions, 5);
    if self.autocomplete.replace(state).is_none() {
      self.emit(EditorEvent::AutocompleteToggled(true));
    }
  }

  pub(crate) fn refresh_open_slash_menu(&mut self) {
    let Some(open) = self.autocomplete.as_ref() else {
      return;
    };
    if !matches!(
      open.kind,
      Some(
        crate::input::autocomplete::SuggestionKind::SlashCommand
          | crate::input::autocomplete::SuggestionKind::Argument
      )
    ) {
      return;
    }
    let selected = open.selected_item().map(|item| item.value);
    let (max_visible, forced, kind) = (open.max_visible, open.forced, open.kind);
    let lookup = self.autocomplete_provider.as_ref().and_then(|provider| {
      provider.get_suggestions(&self.lines, self.cursor_line, self.cursor_col, forced)
    });
    let rows = match lookup {
      Some(crate::input::autocomplete::SuggestionLookup::Ready(rows))
        if rows.kind == kind && !rows.items.is_empty() =>
      {
        rows
      }
      _ => {
        self.autocomplete = None;
        self.emit(EditorEvent::AutocompleteToggled(false));
        return;
      }
    };
    let mut state = menu_with_best_match(rows, max_visible);
    state.forced = forced;
    let kept = selected.and_then(|value| state.items.iter().position(|item| item.value == value));
    if let Some(index) = kept {
      state.set_selected_index(index);
    }
    self.autocomplete = Some(state);
  }

  pub(crate) fn refresh_autocomplete_after_edit(&mut self, retrigger: bool) {
    if self.lines.iter().all(|line| line.trim().is_empty()) {
      self.cancel_autocomplete();
      return;
    }
    if let Some(state) = &self.autocomplete {
      self.request_autocomplete(state.forced, false);
      return;
    }
    if retrigger
      && (self.current_slash_command_context().is_some()
        || ends_with_symbol_token(&char_prefix(&self.lines[self.cursor_line], self.cursor_col)))
    {
      self.request_autocomplete(false, false);
    }
  }

  pub fn cancel_autocomplete(&mut self) {
    let was = self.autocomplete.is_some();
    self.autocomplete = None;
    self.pending_autocomplete = None;
    self.autocomplete_search = None;
    if was {
      self.emit(EditorEvent::AutocompleteToggled(false));
    }
  }
}

fn menu_with_best_match(
  suggestions: crate::input::autocomplete::Suggestions,
  max_visible: usize,
) -> crate::input::autocomplete::AutocompleteState {
  let matching_prefix =
    if suggestions.kind == Some(crate::input::autocomplete::SuggestionKind::SlashCommand) {
      suggestions
        .prefix
        .strip_prefix('/')
        .unwrap_or(&suggestions.prefix)
        .to_string()
    } else {
      suggestions.prefix.clone()
    };
  let mut state = crate::input::autocomplete::AutocompleteState::new(
    suggestions.items,
    max_visible,
    suggestions.prefix,
    suggestions.kind,
  );
  if let Some(index) = state.best_match_index(&matching_prefix) {
    state.set_selected_index(index);
  }
  state
}
