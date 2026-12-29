use serde::{Deserialize, Serialize};

use crate::effects::RanEffect;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiffScope {
  #[default]
  Turn,
  All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoReply {
  pub restored: Vec<String>,
  pub turn: u64,
  pub left: u64,
  pub not_undone: Vec<RanEffect>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnDiffReply {
  pub diff: String,
  pub paths: Vec<String>,
  pub skipped: Vec<String>,
}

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
