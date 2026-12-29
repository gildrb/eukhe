use eukhe_bend::rules::irreversible;
use eukhe_types::effects::{EditorPermissionRequest, EditorVerdict, EffectClass};

use crate::lifecycle::deps::EditorPermissionSink;

pub(crate) const EDITOR_REFUSED: &str = "the editor refused it";

pub(crate) async fn allows(
  sink: Option<EditorPermissionSink>,
  request_id: String,
  tool_call_id: Option<String>,
  command: String,
  classes: Vec<EffectClass>,
) -> bool {
  let Some(sink) = sink else {
    return true;
  };
  if !irreversible::is_irreversible(&classes) {
    return true;
  }
  let verdict = sink(EditorPermissionRequest {
    request_id,
    tool_call_id,
    command,
    classes,
    agent: None,
  })
  .await;
  verdict != EditorVerdict::Reject
}
