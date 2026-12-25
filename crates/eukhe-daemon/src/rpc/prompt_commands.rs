use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_core::durable::{
  classify_prompt_command, execute_removed_command, execute_session_command, EukheSession,
  PromptCommand, SessionCommand,
};
use eukhe_durable::errors::ConversationBusy;
use eukhe_durable::harness::types::{InputSubmissionDraft, WhenBusy};
use eukhe_durable::harness::Conversation;
use eukhe_durable::session::SessionError;
use eukhe_durable::types::TaskOutcome;
use eukhe_types::budget::RunKind;
use eukhe_types::input_origin::InputOrigin;
use serde_json::Value;

use super::commands::RpcState;
use super::error::RpcCommandError;
use super::protocol::{self, ResponseData};
use super::reads::{is_busy, rpc_context};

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
  let session = &handle.session;
  let main = session.main();
  let cx = rpc_context();
  if let Some(command) = classify_prompt_command(message) {
    match command {
      PromptCommand::Session(command) => {
        run_session_command(state, session, &main, &command, &cx).await?;
      }
      PromptCommand::Removed(command) => {
        let _ops = state.session_ops.lock().await;
        execute_removed_command(&main, &command, &cx).await?;
      }
    }
    return Ok(ResponseData::Absent);
  }
  let message = if behavior.is_none() && is_busy(session.harness(), main.id(), &cx).await? {
    message.to_owned()
  } else {
    begin_message(session, &main, message, &cx).await?
  };
  let draft = InputSubmissionDraft {
    request_id: None,
    content: protocol::command_content(&message, images),
    when_busy: Some(behavior.unwrap_or(WhenBusy::Reject)),
    origin: InputOrigin::User,
    entry: None,
  };
  main.submit(draft, &cx).await.map_err(|error| {
    if is_busy_refusal(&error) {
      RpcCommandError::PromptWhileBusy { source: error }
    } else {
      RpcCommandError::Session(error)
    }
  })?;
  Ok(ResponseData::Absent)
}

fn is_busy_refusal(error: &SessionError) -> bool {
  if let SessionError::Other(inner) = error {
    inner.downcast_ref::<ConversationBusy>().is_some()
  } else {
    false
  }
}

async fn run_session_command(
  state: &RpcState,
  session: &EukheSession,
  main: &Conversation,
  command: &SessionCommand,
  cx: &Context,
) -> Result<(), RpcCommandError> {
  let outcome = {
    let _ops = state.session_ops.lock().await;
    execute_session_command(session, main, command, cx).await
  };
  if let Some(error) = outcome.error {
    return Err(error.into());
  }
  if let Some(task) = outcome.compaction {
    let settled = session.harness().wait_for_task(task, cx).await?;
    match settled.outcome {
      TaskOutcome::Completed { .. } => {}
      TaskOutcome::Failed { error, .. } | TaskOutcome::Faulted { error } => {
        return Err(RpcCommandError::CompactionFailed {
          message: error.message,
        });
      }
      TaskOutcome::Aborted { reason, .. } => {
        return Err(RpcCommandError::CompactionAborted { reason });
      }
      TaskOutcome::Orphaned { reason } => {
        return Err(RpcCommandError::CompactionOrphaned { reason });
      }
    }
  }
  Ok(())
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
  let session = &handle.session;
  let main = session.main();
  let cx = rpc_context();
  let message = begin_message(session, &main, message, &cx).await?;
  let draft = InputSubmissionDraft {
    request_id: None,
    content: protocol::command_content(&message, images),
    when_busy: Some(when_busy),
    origin: InputOrigin::User,
    entry: None,
  };
  main.submit(draft, &cx).await?;
  Ok(ResponseData::Absent)
}

async fn begin_message(
  session: &EukheSession,
  main: &Conversation,
  text: &str,
  cx: &Context,
) -> Result<String, RpcCommandError> {
  let joins = is_busy(session.harness(), main.id(), cx).await?;
  let gate = session.budget();
  let text = text.to_owned();
  Ok(
    tokio::task::spawn_blocking(move || {
      let kind = gate.run_kind().unwrap_or(RunKind::Interactive);
      gate.begin_message(kind, joins, &text)
    })
    .await??,
  )
}

#[cfg(test)]
#[path = "prompt_commands_tests.rs"]
mod tests;
