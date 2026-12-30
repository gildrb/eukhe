use std::sync::Arc;

use eukhe_core::lifecycle::submission::configured::ConfiguredPromptError;
use eukhe_durable::harness::types::WhenBusy;
use serde_json::Value;

use super::commands::RpcState;
use super::error::RpcCommandError;
use super::protocol::{self, ResponseData};
use super::reads::rpc_context;

/// # Errors
pub(crate) async fn prompt(
  state: &Arc<RpcState>,
  payload: &Value,
) -> Result<ResponseData, RpcCommandError> {
  let Some(message) = payload.get("message").and_then(Value::as_str) else {
    return Err(::core::convert::Into::into(RpcCommandError::missing(
      "prompt",
      "a message",
    )));
  };
  let images = protocol::command_images(payload);
  let behavior = protocol::command_streaming_behavior(payload);
  let handle = state.session.handle().await;
  handle
    .session
    .submit_configured(
      message,
      move || protocol::command_content(message, images),
      behavior,
      state.session_ops.lock(),
      &rpc_context(),
    )
    .await?;
  Ok(ResponseData::Absent)
}

impl From<ConfiguredPromptError> for RpcCommandError {
  fn from(error: ConfiguredPromptError) -> Self {
    match error {
      ConfiguredPromptError::Busy(source) => Self::PromptWhileBusy { source },
      ConfiguredPromptError::Session(error) => Self::Session(error),
      ConfiguredPromptError::Command(error) => Self::SessionCommand(error),
      ConfiguredPromptError::CompactionFailed(message) => Self::CompactionFailed { message },
      ConfiguredPromptError::CompactionAborted(reason) => Self::CompactionAborted { reason },
      ConfiguredPromptError::CompactionOrphaned(reason) => Self::CompactionOrphaned { reason },
    }
  }
}

/// # Errors
pub(crate) async fn steer_or_follow_up(
  state: &Arc<RpcState>,
  payload: &Value,
  name: &str,
) -> Result<ResponseData, RpcCommandError> {
  let Some(message) = payload.get("message").and_then(Value::as_str) else {
    return Err(::core::convert::Into::into(RpcCommandError::missing(
      name,
      "a message",
    )));
  };
  let images = protocol::command_images(payload);
  let when_busy = if name == "steer" {
    WhenBusy::Steer
  } else {
    WhenBusy::FollowUp
  };
  let handle = state.session.handle().await;
  handle
    .session
    .acknowledge_prompt(
      protocol::command_content(message, images),
      when_busy,
      &rpc_context(),
    )
    .await?;
  Ok(ResponseData::Absent)
}

#[cfg(test)]
#[path = "prompt_commands_tests.rs"]
mod tests;
