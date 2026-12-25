use super::*;

fn kb() -> KeybindingsManager {
  KeybindingsManager::new()
}

#[test]
fn no_argument_opens_the_picker_with_the_current_size_checked() {
  let WorkflowSizeCommand::Open(picker) = workflow_size_command("", Some(WorkflowSize::Large))
  else {
    panic!("expected the picker to open")
  };
  assert_eq!(
    (
      picker.checked(WorkflowSize::Large),
      picker.checked(WorkflowSize::Small)
    ),
    (Some(true), Some(false))
  );
}

#[test]
fn a_size_applies_and_anything_else_is_unknown() {
  assert!(matches!(
    workflow_size_command(" SMALL ", None),
    WorkflowSizeCommand::Apply(WorkflowSize::Small)
  ));
  assert!(matches!(
      workflow_size_command("huge", None),
      WorkflowSizeCommand::Unknown(requested) if requested == "huge"
  ));
}

#[test]
fn enter_applies_the_selected_size_and_escape_cancels() {
  let mut picker = WorkflowSizePicker::new(None);
  assert_eq!(
    picker.handle_key("down", &kb()),
    WorkflowSizePickerAction::None
  );
  assert_eq!(
    picker.handle_key("enter", &kb()),
    WorkflowSizePickerAction::Apply(WorkflowSize::Medium)
  );
  assert_eq!(
    picker.handle_key("escape", &kb()),
    WorkflowSizePickerAction::Cancel
  );
}
