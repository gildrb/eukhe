use crate::config_selector::{ConfigSelector, SelectorKind, SelectorRow};
use crate::keybindings::KeybindingsManager;
use crate::theme::Theme;
use crate::Line;

/// The reasoning-level descriptions the TS selector lists under each level
/// (TS `LEVEL_DESCRIPTIONS`).
#[must_use]
pub fn level_description(level: &str) -> &'static str {
  match level {
    "off" => "No reasoning",
    "minimal" => "Very brief reasoning",
    "low" => "Light reasoning",
    "medium" => "Moderate reasoning",
    "high" => "Deep reasoning",
    "xhigh" => "Very deep reasoning",
    "max" => "Maximum reasoning",
    _ => "",
  }
}

/// One key press while the picker is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffortPickerAction {
  /// Enter or Space on a level: the caller applies it.
  Apply { level: String },
  /// Esc or Ctrl+C: close without applying.
  Cancel,
  /// Navigation or filter editing only.
  None,
}

/// The outcome of dispatching `/effort [level]` (TS `handleEffortCommand`).
#[derive(Debug)]
pub(crate) enum EffortCommandOutcome {
  /// Open the picker over the session's levels.
  Open(EffortPicker),
  /// The model cannot think: the TS status note.
  Unsupported,
  /// The requested level is not one of the model's: the TS error.
  Unknown {
    requested: String,
    levels: Vec<String>,
  },
  /// The requested level is valid: apply it directly.
  Apply { level: String },
}

/// Dispatch `/effort [level]`: `levels` are the session's available
/// thinking levels (empty when the model cannot think), `current` is the
/// session's active level.
pub(crate) fn effort_command(
  levels: &[String],
  current: Option<&str>,
  arg: &str,
) -> EffortCommandOutcome {
  if levels.is_empty() {
    return EffortCommandOutcome::Unsupported;
  }
  let requested = arg.trim().to_lowercase();
  if requested.is_empty() {
    return EffortCommandOutcome::Open(EffortPicker::new(levels, current));
  }
  if !levels.iter().any(|level| level == &requested) {
    return EffortCommandOutcome::Unknown {
      requested,
      levels: levels.to_vec(),
    };
  }
  EffortCommandOutcome::Apply { level: requested }
}

/// One picker over the session's thinking levels. Rows carry the level as
/// the identity key; the selector owns filtering, navigation, and
/// rendering.
#[derive(Debug)]
pub struct EffortPicker {
  selector: ConfigSelector,
  levels: Vec<String>,
}

impl EffortPicker {
  /// Build the picker: one item row per level (label = level,
  /// description as the secondary filter field), the current level
  /// checked.
  #[must_use]
  pub fn new(levels: &[String], current: Option<&str>) -> Self {
    let rows = levels
      .iter()
      .map(|level| SelectorRow::Item {
        key: level.clone(),
        label: level.clone(),
        checked: current == Some(level.as_str()),
        type_label: level_description(level).to_string(),
        path: String::new(),
      })
      .collect();
    EffortPicker {
      selector: ConfigSelector::with_kind(rows, SelectorKind::Effort),
      levels: levels.to_vec(),
    }
  }

  /// One bracketed paste into the search (the config selector's own
  /// paste path).
  pub fn paste(&mut self, text: &str) {
    self.selector.paste(text);
  }

  /// The session's levels the picker was built over.
  #[must_use]
  pub fn levels(&self) -> &[String] {
    &self.levels
  }

  /// The checked state of one level's row.
  #[must_use]
  pub fn checked(&self, level: &str) -> Option<bool> {
    self.selector.checked(level)
  }

  /// One key id. Cancel keys close without applying; Enter/Space apply
  /// the level at the selection (single-select).
  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> EffortPickerAction {
    self.selector.pick(
      key,
      kb,
      EffortPickerAction::Cancel,
      EffortPickerAction::None,
      |level| EffortPickerAction::Apply { level },
    )
  }

  /// The picker's rendered frame (the shared menu-panel grammar).
  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    self.selector.render(theme, width, kb)
  }

  /// The level rows the picker's list window renders (the click
  /// surface's item-row span).
  #[must_use]
  pub fn visible_window(&self) -> (usize, usize) {
    self.selector.visible_window()
  }

  /// Move the selection to one filtered row (the click grammar's row
  /// select -- the arrow keys' exact movement, no apply).
  pub fn select_position(&mut self, position: usize) {
    self.selector.select_position(position);
  }
}

#[cfg(test)]
#[path = "effort_picker_tests.rs"]
mod tests;
