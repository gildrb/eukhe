use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::custom_entry_draft;
use eukhe_core::durable::rlm::{refine_now, RefineRequest};
use eukhe_durable::harness::types::{WhenBusy, WriteSubmissionDraft};
use eukhe_durable::harness::Conversation;
use eukhe_types::daemon::SessionEvent;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::UserContent;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::worker::{parse_prompt_images, submit_input, CommandResult, InputRequest, Worker};

/// The session-action recovery snapshot format this port restores (TS
/// `SESSION_ACTION_RECOVERY_FORMAT_VERSION`).
const SESSION_ACTION_RECOVERY_FORMAT_VERSION: u64 = 1;

impl Worker {
  /// `append_custom_message { message }` (TS `session.sendCustomMessage`
  /// default path): append the custom row durably; the event bridge
  /// broadcasts its `message_start`/`message_end` pair.
  pub(crate) async fn handle_append_custom_message(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let Some(row) = CustomRow::parse(payload.get("message")) else {
      return Err(::core::convert::Into::into(anyhow::Error::msg(
        "append_custom_message requires a custom message",
      )));
    };
    write_custom_row(&hosted.main()?, row).await?;
    Ok(None)
  }

  /// `restore_next_turn { messages }` (TS
  /// `restorePendingNextTurnMessages`): the custom rows land, in order,
  /// before the next delivered turn's prompt — written now when the
  /// conversation is idle, else queued in the inbox for the next boundary.
  pub(crate) async fn handle_restore_next_turn(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let Some(messages) = payload.get("messages").and_then(Value::as_array) else {
      return Err(::core::convert::Into::into(anyhow::Error::msg(
        "restore_next_turn requires a messages array",
      )));
    };
    let Some(rows) = messages
      .iter()
      .map(|message| CustomRow::parse(Some(message)))
      .collect::<Option<Vec<_>>>()
    else {
      return Err(::core::convert::Into::into(anyhow::Error::msg(
        "restore_next_turn requires custom messages",
      )));
    };
    let main = hosted.main()?;
    for row in rows {
      write_custom_row(&main, row).await?;
    }
    Ok(None)
  }

  /// `restore_actions { snapshot }` (TS `restoreSessionActions`): the
  /// crash-recovery snapshot of queued session actions. The TS-verbatim
  /// validation errors fail the command; every restored action is
  /// admitted on its delivery lane (steer for `next_turn_boundary`,
  /// follow-up for `when_run_idle`) under the request id
  /// `restored-action:<id>`, and the response carries the restored count.
  pub(crate) async fn handle_restore_actions(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let Some(snapshot) = payload.get("snapshot").and_then(Value::as_object) else {
      return Err(::core::convert::Into::into(anyhow::Error::msg(
        "restore_actions requires a snapshot",
      )));
    };
    let format_version = snapshot
      .get("formatVersion")
      .and_then(Value::as_u64)
      .unwrap_or_default();
    if format_version != SESSION_ACTION_RECOVERY_FORMAT_VERSION {
      return Err(anyhow::anyhow!(
        "Unsupported session action recovery format version: {format_version}"
      ));
    }
    let Some(actions) = snapshot.get("actions").and_then(Value::as_array) else {
      return Err(::core::convert::Into::into(anyhow::Error::msg(
        "restore_actions requires a snapshot actions array",
      )));
    };
    let mut seen_ids = std::collections::HashSet::new();
    for action in actions {
      let Some(id) = action.get("id").and_then(Value::as_str) else {
        return Err(::core::convert::Into::into(anyhow::Error::msg(
          "restore_actions requires an action id",
        )));
      };
      if !seen_ids.insert(id) {
        return Err(anyhow::anyhow!("Duplicate session action id: {id}"));
      }
      let payload = action.get("payload").unwrap_or(&Value::Null);
      if payload.get("kind").and_then(Value::as_str) == Some("turn") {
        let records = payload.get("records").and_then(Value::as_array);
        if records
          .into_iter()
          .flatten()
          .any(|record| record.get("ownerActionId").and_then(Value::as_str) != Some(id))
        {
          return Err(anyhow::anyhow!(
            "Session action {id} has invalid delivery correlation"
          ));
        }
      }
      if let Some(row) = payload.get("customMessage") {
        if crate::child_status_notices::is_reserved_child_status_custom_type(row) {
          return Err(anyhow::anyhow!(
            "{} (action {id})",
            crate::child_status_notices::reserved_intake_error()
          ));
        }
      }
    }
    let main = hosted.main()?;
    let admission = crate::worker::RunAdmission::enter(&self.core).await;
    for action in actions {
      let id = action.get("id").and_then(Value::as_str).unwrap_or_default();
      let payload = action.get("payload").unwrap_or(&Value::Null);
      let request = InputRequest {
        text: payload
          .get("text")
          .and_then(Value::as_str)
          .unwrap_or_default()
          .to_string(),
        images: parse_prompt_images(payload),
        custom_row: payload
          .get("customMessage")
          .filter(|message| !message.is_null())
          .cloned(),
        when_busy: if action.get("delivery").and_then(Value::as_str) == Some("next_turn_boundary") {
          WhenBusy::Steer
        } else {
          WhenBusy::FollowUp
        },
        request_id: Some(format!("restored-action:{id}")),
        origin: InputOrigin::User,
      };
      submit_input(&main, &request, &admission, &BACKGROUND_CONTEXT)
        .await
        .map_err(|error| anyhow::Error::msg(crate::error_chain::ErrorChain(&error).to_string()))?;
    }
    Ok(Some(json!({ "restored": actions.len() })))
  }

  /// `refine { instructions?, rollbackId?, global? }` (TS
  /// `session.refine`): run the refinement on the main conversation
  /// (plan, apply, persist the harness state, commit the audit, outcome
  /// and notice rows) and answer the `RefinementResult`.
  pub(crate) async fn handle_refine(&self, payload: &Value) -> CommandResult {
    let hosted = self.ready_session()?;
    let request = RefineRequest {
      instructions: payload
        .get("instructions")
        .and_then(Value::as_str)
        .map(str::to_string),
      rollback_id: payload
        .get("rollbackId")
        .and_then(Value::as_str)
        .map(str::to_string),
      global: payload
        .get("global")
        .and_then(Value::as_bool)
        .unwrap_or(false),
    };
    let refined = async {
      let main = hosted.main()?;
      refine_now(hosted.deps(), &main, request, &BACKGROUND_CONTEXT).await
    }
    .await;
    let result = refined.inspect_err(|error| {
      // A failed refinement commits nothing: the failure event
      // (TS `refine_failed`) is the worker's to emit.
      self.emit_worker_event(SessionEvent::RefineFailed {
        error: format!("{error:#}"),
      });
    })?;
    // The committed audit row carries `refine_complete` through
    // the event bridge; answer once it reached the wire.
    hosted.events_delivered().await;
    Ok(Some(serde_json::to_value(&result).unwrap_or(Value::Null)))
  }
}

/// Write one validated custom row as an `eukhe.custom` entry on
/// `conversation`: at once when idle or when display-only, else at the next
/// boundary.
pub(crate) async fn write_custom_row(
  conversation: &Conversation,
  row: CustomRow<'_>,
) -> anyhow::Result<()> {
  let content = UserContent::deserialize(row.content)?;
  let entry = custom_entry_draft(
    row.custom_type,
    content,
    row.display,
    row.details.cloned(),
    row.timestamp,
  )?;
  conversation
    .submit(
      WriteSubmissionDraft {
        request_id: None,
        entry,
      },
      &BACKGROUND_CONTEXT,
    )
    .await?;
  Ok(())
}

/// Validated input fields for a durable custom row.
pub(crate) struct CustomRow<'a> {
  pub(crate) custom_type: &'a str,
  pub(crate) content: &'a Value,
  pub(crate) display: bool,
  pub(crate) details: Option<&'a Value>,
  pub(crate) timestamp: u64,
}

impl<'a> CustomRow<'a> {
  fn parse(message: Option<&'a Value>) -> Option<Self> {
    let message = message?.as_object()?;
    let custom_type = message.get("customType")?.as_str()?;
    let content = message.get("content")?;
    if !matches!(content, Value::String(_) | Value::Array(_)) {
      return None;
    }
    Some(Self {
      custom_type,
      content,
      display: message
        .get("display")
        .and_then(Value::as_bool)
        .unwrap_or(true),
      details: message.get("details").filter(|details| !details.is_null()),
      timestamp: crate::util::now_ms(),
    })
  }
}

/// One durable row in its wire message form (`role: "custom"`): the shape
/// `message_start`/`message_end` pairs carry and TS sessions keep in
/// `agent.state.messages`.
pub(crate) fn custom_row_value(message: &eukhe_types::session::CustomMessage) -> Value {
  serde_json::to_value(eukhe_types::session::AgentMessage::Custom(message.clone()))
    .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests;
