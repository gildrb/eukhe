use crate::keybindings::KeybindingsManager;
use crate::menu_panel::{hint_row, key_hint, menu_move_selection, menu_row};
use crate::theme::{Theme, ThemeColor};
use crate::width::truncate_line;
use crate::Line;

/// One answer to the pending question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmAction {
  /// Enter on an option: its label.
  Select(String),
  /// Escape or ctrl+c: the question was declined.
  Cancel,
  /// Navigation only.
  None,
}

/// A pending confirm. Owns the editor dock while open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmPanel {
  title: String,
  message: Vec<String>,
  options: Vec<String>,
  selected: usize,
}

impl ConfirmPanel {
  /// The Yes/No confirm of a pending question (`title`, `message`).
  pub fn yes_no(title: &str, message: &str) -> Self {
    ConfirmPanel {
      title: title.to_string(),
      message: message
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect(),
      options: vec!["Yes".to_string(), "No".to_string()],
      selected: 0,
    }
  }

  /// The question the panel asks: its message's first line, else its
  /// title.
  #[must_use]
  pub fn question(&self) -> &str {
    self.message.first().unwrap_or(&self.title)
  }

  /// One key id (TS `handleInput`: up/down move, confirm selects, escape
  /// and ctrl+c cancel).
  pub fn handle_key(&mut self, kb: &KeybindingsManager, id: &str) -> ConfirmAction {
    let matches = kb.matcher(id);
    if id == "ctrl+c" {
      return ConfirmAction::Cancel;
    }
    if matches("tui.select.cancel") {
      return ConfirmAction::Cancel;
    }
    if let Some(selected) =
      menu_move_selection(self.options.len(), self.selected, 0, false, matches)
    {
      self.selected = selected;
      return ConfirmAction::None;
    }
    if matches("tui.select.confirm") {
      return ConfirmAction::Select(self.options.get(self.selected).cloned().unwrap_or_default());
    }
    ConfirmAction::None
  }

  /// The pane's rendered rows.
  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    lines.push(Vec::new());
    lines.push(vec![crate::Span::raw(format!("  {}", self.title))]);
    for line in &self.message {
      let row = vec![theme.fg_span(ThemeColor::Muted, format!("  {line}"))];
      lines.push(truncate_line(&row, width, ""));
    }
    lines.push(Vec::new());
    for (index, option) in self.options.iter().enumerate() {
      lines.push(menu_row(
        theme,
        width,
        vec![crate::Span::raw(option.clone())],
        &[],
        index == self.selected,
      ));
    }
    lines.push(Vec::new());
    lines.push(hint_row(theme, width, &hint(kb)));
    lines
  }
}

/// The pane's key hint: the shared hint-row grammar, this surface's
/// vocabulary (an unbound action is omitted, never advertised with a
/// default key).
fn hint(kb: &KeybindingsManager) -> String {
  [
    key_hint(kb, &["tui.select.up", "tui.select.down"], "navigate"),
    key_hint(kb, &["tui.select.confirm"], "select"),
    key_hint(kb, &["tui.select.cancel"], "close"),
  ]
  .into_iter()
  .flatten()
  .collect::<Vec<String>>()
  .join(crate::glyphs::SEP)
}

#[cfg(test)]
#[path = "confirm_tests.rs"]
mod tests;
