use crate::input::keybindings::KeybindingsManager;
use crate::panels::config_selector::{ConfigSelector, SelectorKind, SelectorRow};
use crate::preferences::theme::Theme;
use crate::Line;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffortPickerAction {
  Apply { level: String },
  Cancel,
  None,
}

#[derive(Debug)]
pub(crate) enum EffortCommandOutcome {
  Open(EffortPicker),
  Unsupported,
  Unknown {
    requested: String,
    levels: Vec<String>,
  },
  Apply {
    level: String,
  },
}

pub(crate) fn effort_command(
  levels: &[String],
  current: Option<&str>,
  arg: &str,
) -> EffortCommandOutcome {
  if levels.is_empty() || levels == ["off"] {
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

#[derive(Debug)]
pub struct EffortPicker {
  selector: ConfigSelector,
  levels: Vec<String>,
}

impl EffortPicker {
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

  pub(crate) fn take_search(&mut self, pending: Self) {
    self.selector.take_search(pending.selector);
  }

  pub fn paste(&mut self, text: &str) {
    self.selector.paste(text);
  }

  #[must_use]
  pub fn levels(&self) -> &[String] {
    &self.levels
  }

  #[must_use]
  pub fn checked(&self, level: &str) -> Option<bool> {
    self.selector.checked(level)
  }

  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> EffortPickerAction {
    self.selector.pick(
      key,
      kb,
      EffortPickerAction::Cancel,
      EffortPickerAction::None,
      |level| EffortPickerAction::Apply { level },
    )
  }

  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    self.selector.render(theme, width, kb)
  }

  #[must_use]
  pub fn visible_window(&self) -> (usize, usize) {
    self.selector.visible_window()
  }

  pub fn select_position(&mut self, position: usize) {
    self.selector.select_position(position);
  }
}

#[cfg(test)]
mod tests;
