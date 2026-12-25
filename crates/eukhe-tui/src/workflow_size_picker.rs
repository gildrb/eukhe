use eukhe_types::workflow::WorkflowSize;

use crate::config_selector::{ConfigSelector, SelectorKind, SelectorRow};
use crate::keybindings::KeybindingsManager;
use crate::theme::Theme;
use crate::Line;

#[must_use]
pub fn size_description(size: WorkflowSize) -> String {
  let limits = size.limits();
  format!("{} agents at once", limits.concurrency)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowSizePickerAction {
  Apply(WorkflowSize),
  Cancel,
  None,
}

#[derive(Debug)]
pub(crate) enum WorkflowSizeCommand {
  Open(WorkflowSizePicker),
  Apply(WorkflowSize),
  Unknown(String),
}

pub(crate) fn workflow_size_command(
  arg: &str,
  current: Option<WorkflowSize>,
) -> WorkflowSizeCommand {
  let requested = arg.trim().to_lowercase();
  if requested.is_empty() {
    return WorkflowSizeCommand::Open(WorkflowSizePicker::new(current));
  }
  if let Some(size) = WorkflowSize::parse(&requested) {
    WorkflowSizeCommand::Apply(size)
  } else {
    WorkflowSizeCommand::Unknown(requested)
  }
}

#[derive(Debug)]
pub struct WorkflowSizePicker {
  selector: ConfigSelector,
}

impl WorkflowSizePicker {
  #[must_use]
  pub fn new(current: Option<WorkflowSize>) -> Self {
    let rows = WorkflowSize::ALL
      .iter()
      .map(|size| SelectorRow::Item {
        key: size.as_str().to_owned(),
        label: size.as_str().to_owned(),
        checked: current == Some(*size),
        type_label: size_description(*size),
        path: String::new(),
      })
      .collect();
    Self {
      selector: ConfigSelector::with_kind(rows, SelectorKind::WorkflowSize),
    }
  }

  pub fn paste(&mut self, text: &str) {
    self.selector.paste(text);
  }

  #[must_use]
  pub fn checked(&self, size: WorkflowSize) -> Option<bool> {
    self.selector.checked(size.as_str())
  }

  pub fn handle_key(&mut self, key: &str, kb: &KeybindingsManager) -> WorkflowSizePickerAction {
    self.selector.pick(
      key,
      kb,
      WorkflowSizePickerAction::Cancel,
      WorkflowSizePickerAction::None,
      |key| {
        WorkflowSize::parse(&key).map_or(
          WorkflowSizePickerAction::None,
          WorkflowSizePickerAction::Apply,
        )
      },
    )
  }

  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    self.selector.render(theme, width, kb)
  }
}

#[cfg(test)]
#[path = "workflow_size_picker_tests.rs"]
mod tests;
