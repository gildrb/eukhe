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
