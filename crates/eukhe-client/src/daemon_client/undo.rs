use anyhow::Result;
use eukhe_types::daemon::DaemonCommand;
use eukhe_types::undo::{DiffScope, TurnDiffReply, UndoReply};
use serde_json::Map;

use super::DaemonClient;

impl DaemonClient {
  /// # Errors
  pub async fn undo_turn(&self, active_session_id: &str) -> Result<UndoReply> {
    self
      .request_typed(DaemonCommand::UndoTurn {
        id: None,
        active_session_id: active_session_id.to_string(),
        rest: Map::default(),
      })
      .await
  }

  /// # Errors
  pub async fn get_turn_diff(
    &self,
    active_session_id: &str,
    scope: DiffScope,
  ) -> Result<TurnDiffReply> {
    self
      .request_typed(DaemonCommand::GetTurnDiff {
        id: None,
        active_session_id: active_session_id.to_string(),
        scope,
        rest: Map::default(),
      })
      .await
  }
}
