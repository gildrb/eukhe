use serde::{Deserialize, Serialize};

use crate::effects::RanEffect;

/// What `/diff` compares the workspace with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffScope {
  /// The start of the newest turn not undone.
  #[default]
  Turn,
  /// The start of the session's first turn (`/diff all`).
  All,
}

/// The `undo_turn` response data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoReply {
  /// The workspace paths written back or removed, sorted.
  pub restored: Vec<String>,
  /// The turn whose start the workspace is back at.
  pub turn: u64,
  /// How many more turns `/undo` can take back.
  pub left: u64,
  /// The irreversible effects of the undone prompt's run, in ledger
  /// order: they ran, and `/undo` does not take them back.
  pub not_undone: Vec<RanEffect>,
}

/// The `get_turn_diff` response data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnDiffReply {
  /// The unified diff from the snapshot to the workspace.
  pub diff: String,
  /// The paths that differ, sorted.
  pub paths: Vec<String>,
  /// Paths held back (ignored, over the size cap, nested repositories as
  /// `dir/`): not compared.
  pub skipped: Vec<String>,
}

/// What an undo prints: the prompt the workspace is back at, each path
/// restored, how many prompts are left, then each irreversible effect of
/// the undone prompt's run under `Not undone (irreversible):` (none when
/// it had none).
#[must_use]
pub fn undo_text(reply: &UndoReply) -> String {
  let count = match reply.restored.len() {
    1 => "1 path".to_owned(),
    n => format!("{n} paths"),
  };
  let mut lines = vec![format!(
    "Restored the workspace to the start of prompt {} ({count}).",
    reply.turn
  )];
  lines.extend(reply.restored.iter().map(|path| format!("  {path}")));
  lines.push(match reply.left {
    0 => "Nothing more to undo.".to_owned(),
    1 => "1 more prompt to undo.".to_owned(),
    n => format!("{n} more prompts to undo."),
  });
  if !reply.not_undone.is_empty() {
    lines.push("Not undone (irreversible):".to_owned());
    lines.extend(reply.not_undone.iter().map(RanEffect::report_line));
  }
  format!("{}\n", lines.join("\n"))
}

/// What a diff prints: the unified diff (`No changes.` when no path
/// differs), then each path not compared.
#[must_use]
pub fn diff_text(reply: &TurnDiffReply) -> String {
  let mut text = if reply.paths.as_slice().is_empty() {
    "No changes.\n".to_owned()
  } else {
    reply.diff.clone()
  };
  text.extend(
    reply
      .skipped
      .iter()
      .map(|path| format!("Not compared (ignored, too large or a nested repository): {path}\n")),
  );
  text
}

#[cfg(test)]
#[path = "undo_tests.rs"]
mod tests;
