//! `undo_turn` and `get_turn_diff`: the session's workspace snapshots
//! (`eukhe_core::undo`). An undo is refused while a run is going.

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::undo::{turn_diff, undo_turn, UndoError};
use eukhe_types::daemon::DaemonErrorInfo;
use eukhe_types::undo::DiffScope;
use serde_json::Value;

use super::Worker;
use crate::protocol::CommandFailure;

impl Worker {
    /// `undo_turn` (Rust-native): restore the workspace to the start of
    /// the newest turn not undone.
    pub(crate) async fn handle_undo_turn(&self) -> Result<Value, CommandFailure> {
        let hosted = self.ready_session()?;
        let session = hosted.session()?;
        answer(undo_turn(&session, &BACKGROUND_CONTEXT).await)
    }

    /// `get_turn_diff { scope }`: changes since the newest such turn or the first.
    pub(crate) async fn handle_get_turn_diff(
        &self,
        payload: &Value,
    ) -> Result<Value, CommandFailure> {
        let hosted = self.ready_session()?;
        let session = hosted.session()?;
        let scope = diff_scope(payload)
            .map_err(|error| CommandFailure::plain(format!("scope: {error}")))?;
        answer(turn_diff(&session, scope).await)
    }
}

/// The `scope` of a `get_turn_diff` payload: the turn when absent.
///
/// # Errors
///
/// A `scope` that is not `turn` or `all`.
pub(crate) fn diff_scope(payload: &Value) -> Result<DiffScope, serde_json::Error> {
    match payload.get("scope") {
        None | Some(Value::Null) => Ok(DiffScope::default()),
        Some(scope) => serde_json::from_value(scope.clone()),
    }
}

fn answer<T: serde::Serialize>(result: Result<T, UndoError>) -> Result<Value, CommandFailure> {
    let reply = result.map_err(|error| {
        let error_info = match &error {
            UndoError::NothingToUndo => Some(DaemonErrorInfo::NothingToUndo),
            UndoError::NothingToDiff => Some(DaemonErrorInfo::NothingToDiff),
            UndoError::RunInProgress => Some(DaemonErrorInfo::RunInProgress),
            UndoError::NoSnapshots
            | UndoError::Workspace(_)
            | UndoError::NoTurnSnapshot { .. }
            | UndoError::Unread { .. }
            | UndoError::TooLarge { .. }
            | UndoError::Answer(..)
            | UndoError::Git { .. }
            | UndoError::Session(_)
            | UndoError::Io(_)
            | UndoError::Core(_) => None,
        };
        CommandFailure {
            message: error.to_string(),
            error_info,
        }
    })?;
    serde_json::to_value(reply).map_err(|error| CommandFailure::plain(error.to_string()))
}
