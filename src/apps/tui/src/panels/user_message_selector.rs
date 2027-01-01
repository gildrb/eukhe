use crate::input::keybindings::KeybindingsManager;
use crate::panels::config_selector::{list_window, selection_step, wrapped_index};
use crate::panels::menu_panel::{hint_row, key_hint, menu_row, no_match_row, scroll_row};
use crate::preferences::theme::{Theme, ThemeColor};
use crate::{Line, Span};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserMessageItem {
  pub id: String,
  pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserMessageSelectorAction {
  Select(String),
  Cancel,
  None,
}

const MAX_VISIBLE: usize = 10;

pub struct UserMessageSelector {
  messages: Vec<UserMessageItem>,
  selected: usize,
  loading: bool,
}

impl UserMessageSelector {
  pub(crate) fn loading() -> Self {
    Self {
      messages: Vec::new(),
      selected: 0,
      loading: true,
    }
  }

  #[must_use]
  pub fn new(messages: Vec<UserMessageItem>) -> Self {
    let selected = messages.len().saturating_sub(1);
    UserMessageSelector {
      messages,
      selected,
      loading: false,
    }
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.messages.is_empty()
  }

  pub fn handle_key(&mut self, kb: &KeybindingsManager, id: &str) -> UserMessageSelectorAction {
    if self.loading && kb.matches(id, "tui.select.cancel") {
      return UserMessageSelectorAction::Cancel;
    }
    if self.messages.is_empty() {
      return UserMessageSelectorAction::None;
    }
    if let Some(step) = selection_step(kb, id) {
      self.selected = wrapped_index(self.selected, step, self.messages.len());
      UserMessageSelectorAction::None
    } else if kb.matches(id, "tui.select.confirm") {
      let id = self.messages[self.selected].id.clone();
      UserMessageSelectorAction::Select(id)
    } else if kb.matches(id, "tui.select.cancel") {
      UserMessageSelectorAction::Cancel
    } else {
      UserMessageSelectorAction::None
    }
  }

  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    let mut lines: Vec<Line> = vec![
      Vec::new(),
      vec![Span::raw(" Fork from Message")],
      vec![
        Span::raw(" "),
        theme.fg_span(
          ThemeColor::Muted,
          "Select a user message to copy the active path up to that point into a new session"
            .to_string(),
        ),
      ],
      Vec::new(),
    ];
    if self.loading {
      lines.push(no_match_row(theme, width, "Loading messages…"));
    } else if self.messages.is_empty() {
      lines.push(no_match_row(theme, width, "No user messages found"));
    } else {
      let (start, end) = list_window(self.selected, self.messages.len(), MAX_VISIBLE);
      for position in start..end {
        let normalized = self.messages[position]
          .text
          .replace('\n', " ")
          .trim()
          .to_string();
        lines.push(menu_row(
          theme,
          width,
          vec![Span::raw(normalized)],
          &[],
          position == self.selected,
        ));
      }
      if self.messages.len() > MAX_VISIBLE {
        lines.push(scroll_row(
          theme,
          width,
          self.selected + 1,
          self.messages.len(),
        ));
      }
    }
    lines.push(Vec::new());
    lines.push(hint_row(theme, width, &hint(kb)));
    lines
  }
}

fn hint(kb: &KeybindingsManager) -> String {
  [
    key_hint(kb, &["tui.select.up", "tui.select.down"], "navigate"),
    key_hint(kb, &["tui.select.confirm"], "select"),
    key_hint(kb, &["tui.select.cancel"], "close"),
  ]
  .into_iter()
  .flatten()
  .collect::<Vec<String>>()
  .join(crate::render::glyphs::SEP)
}

#[cfg(test)]
mod tests;
