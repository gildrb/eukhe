use crate::config_selector::{ConfigSelector, SelectorKind, SelectorRow};
use crate::keybindings::KeybindingsManager;
use crate::theme::Theme;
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
mod tests {
  use super::*;
  use crate::theme::{ColorMode, Theme};

  fn kb() -> KeybindingsManager {
    KeybindingsManager::new()
  }

  fn theme() -> Theme {
    Theme::builtin("forge", ColorMode::TrueColor)
  }

  fn levels() -> Vec<String> {
    ["off", "low", "medium", "high"]
      .iter()
      .map(ToString::to_string)
      .collect()
  }

  #[test]
  fn an_empty_level_list_reports_the_unsupported_model() {
    assert!(matches!(
      effort_command(&[], None, ""),
      EffortCommandOutcome::Unsupported
    ));
  }

  #[test]
  fn a_missing_argument_opens_the_picker() {
    let outcome = effort_command(&levels(), Some("medium"), "");
    let EffortCommandOutcome::Open(picker) = outcome else {
      panic!("expected the picker to open, got {outcome:?}")
    };
    assert_eq!(picker.checked("medium"), Some(true));
    assert_eq!(picker.checked("low"), Some(false));
  }

  #[test]
  fn a_known_argument_applies_directly() {
    match effort_command(&levels(), None, " HIGH ") {
      EffortCommandOutcome::Apply { level } => assert_eq!(level, "high"),
      outcome => panic!("expected apply, got {outcome:?}"),
    }
  }

  #[test]
  fn an_unknown_argument_carries_the_ts_error_inputs() {
    let available = levels();
    match effort_command(&available, None, "sideways") {
      EffortCommandOutcome::Unknown { requested, levels } => {
        assert_eq!(requested, "sideways");
        assert_eq!(levels, available);
      }
      outcome => panic!("expected unknown, got {outcome:?}"),
    }
  }

  #[test]
  fn enter_applies_the_selected_level_and_escape_cancels() {
    let mut picker = EffortPicker::new(&levels(), None);
    assert_eq!(picker.handle_key("down", &kb()), EffortPickerAction::None);
    assert_eq!(
      picker.handle_key("enter", &kb()),
      EffortPickerAction::Apply {
        level: "low".to_string()
      }
    );
    assert_eq!(
      picker.handle_key("escape", &kb()),
      EffortPickerAction::Cancel
    );
  }

  #[test]
  fn the_frame_lists_levels_and_their_descriptions() {
    let picker = EffortPicker::new(&levels(), None);
    let frame = picker.render(&theme(), 60, &kb());
    let text: Vec<String> = frame
      .iter()
      .map(|line| line.iter().map(|span| span.content.as_str()).collect())
      .collect();
    assert!(text.iter().any(|row| row.contains("Thinking Level")));
    assert!(text.iter().any(|row| row.contains("medium")));
  }
}
