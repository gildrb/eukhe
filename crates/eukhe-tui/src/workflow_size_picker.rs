use eukhe_types::workflow::WorkflowSize;

use crate::config_selector::{ConfigSelector, SelectorKind, SelectorRow};
use crate::keybindings::KeybindingsManager;
use crate::theme::Theme;
use crate::Line;

/// The row description of a size: its limits.
#[must_use]
pub fn size_description(size: WorkflowSize) -> String {
  let limits = size.limits();
  format!("{} agents at once", limits.concurrency)
}

/// One key press while the picker is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowSizePickerAction {
  /// Enter or Space on a size: the caller applies it.
  Apply(WorkflowSize),
  /// Esc or Ctrl+C: close without applying.
  Cancel,
  /// Navigation or filter editing only.
  None,
}

/// The outcome of `/workflows size [size]`.
#[derive(Debug)]
pub(crate) enum WorkflowSizeCommand {
  /// No argument: open the picker.
  Open(WorkflowSizePicker),
  /// A known size: apply it directly.
  Apply(WorkflowSize),
  /// Not a size: the usage error.
  Unknown(String),
}

/// Dispatch `/workflows size [size]`; `current` is the setting's value.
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

/// The picker over the three sizes, the current one checked.
#[derive(Debug)]
pub struct WorkflowSizePicker {
  selector: ConfigSelector,
}

impl WorkflowSizePicker {
  /// Build the picker with `current` checked.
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

  /// One bracketed paste into the search.
  pub fn paste(&mut self, text: &str) {
    self.selector.paste(text);
  }

  /// The checked state of one size's row.
  #[must_use]
  pub fn checked(&self, size: WorkflowSize) -> Option<bool> {
    self.selector.checked(size.as_str())
  }

  /// One key id: cancel keys close; Enter/Space apply the selected size.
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

  /// The picker's rendered frame.
  #[must_use]
  pub fn render(&self, theme: &Theme, width: usize, kb: &KeybindingsManager) -> Vec<Line> {
    self.selector.render(theme, width, kb)
  }
}

#[cfg(test)]
#[path = "workflow_size_picker_tests.rs"]
mod tests;
