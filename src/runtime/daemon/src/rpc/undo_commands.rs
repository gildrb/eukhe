use std::sync::Arc;

use eukhe_core::storage::undo::{turn_diff, undo_turn as undo_session_turn};
use serde_json::Value;

use super::commands::RpcState;
use super::error::RpcCommandError;
use super::protocol::ResponseData;
use super::reads::rpc_context;
use crate::worker::diff_scope;

/// # Errors
pub(crate) async fn undo_turn(state: &Arc<RpcState>) -> Result<ResponseData, RpcCommandError> {
  let session = state.session.session().await;
  let reply = undo_session_turn(&session, &rpc_context()).await?;
  ResponseData::serialized(reply)
}

/// # Errors
pub(crate) async fn get_turn_diff(
  state: &Arc<RpcState>,
  payload: &Value,
) -> Result<ResponseData, RpcCommandError> {
  let Ok(scope) = diff_scope(payload) else {
    return Err(::core::convert::Into::into(RpcCommandError::missing(
      "get_turn_diff",
      "scope",
    )));
  };
  let session = state.session.session().await;
  let reply = turn_diff(&session, scope).await?;
  ResponseData::serialized(reply)
}
