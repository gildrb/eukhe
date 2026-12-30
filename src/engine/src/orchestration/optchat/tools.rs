use std::sync::Arc;

use eukhe_ai::typebox::{Options, Type};
use eukhe_chord::context::Context;
use eukhe_durable::harness::define::define_tool;
use eukhe_durable::harness::types::ToolRegistration;
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{ConversationId, DocumentReader};

use super::lines::chat_text;
use crate::execution::tool_contract;
use crate::orchestration::children::find_child;
use crate::session::memory::{Memory, Zoomed, DATE_TOOL_DESCRIPTION, ZOOM_TOOL_DESCRIPTION};
use crate::storage::{read_main_transcript, SessionLocation};

const ZOOM_VERSION: &str = "zoom@2";
const DATE_VERSION: &str = "date@1";

const NO_MEMORY: &str = "This session has no chat memory: zoom on a line and date read the chat view, which only a session with chat memory has.";

const CHILD_PREFIX: &str = "child:";

pub(crate) fn memory_tools(memory: Option<Memory>) -> Vec<Arc<ToolRegistration>> {
  let zoom_memory = memory.clone();
  let zoom = ToolRegistration::new(
    "zoom",
    ZOOM_TOOL_DESCRIPTION,
    tool_contract::parameters(
      2,
      [
        (
          "id",
          Type::union([
            Type::integer_with(Options::new().set("minimum", 0)),
            Type::string(),
          ]),
        ),
        (
          "n",
          Type::optional(Type::integer_with(Options::new().set("minimum", 1))),
        ),
      ],
    ),
    move |params, api, cx| {
      let memory = zoom_memory.clone();
      async move {
        let zoomed = if let Some(name) = params.get("id").and_then(serde_json::Value::as_str) {
          Zoomed {
            text: agent_chat(&*api, api.conversation_id(), name, &cx).await?,
            images: Vec::new(),
          }
        } else {
          let id = integer_argument(&params, "id")?;
          let count = integer_argument(&params, "n")?;
          chat_memory(memory)?
            .selected(Some(api.conversation_id()))
            .map_err(|error| memory_error(&error))?
            .zoom(id, count)
            .await
            .map_err(|error| memory_error(&error))?
        };
        Ok(tool_contract::result(
          zoomed.text,
          zoomed.images,
          serde_json::json!({ "version": ZOOM_VERSION }),
        ))
      }
    },
  );
  let date = ToolRegistration::new(
    "date",
    DATE_TOOL_DESCRIPTION,
    tool_contract::parameters(
      1,
      [("id", Type::integer_with(Options::new().set("minimum", 0)))],
    ),
    move |params, api, _cx| {
      let memory = memory.clone();
      async move {
        let id = integer_argument(&params, "id")?;
        let text = chat_memory(memory)?
          .selected(Some(api.conversation_id()))
          .map_err(|error| memory_error(&error))?
          .date(id)
          .await
          .map_err(|error| memory_error(&error))?;
        Ok(tool_contract::result(
          text,
          [],
          serde_json::json!({ "version": DATE_VERSION }),
        ))
      }
    },
  );
  vec![define_tool(zoom), define_tool(date)]
}

/// # Errors
#[tracing::instrument(name = "optchat.agent_chat", skip(reader, cx))]
pub(crate) async fn agent_chat(
  reader: &(impl DocumentReader + ?Sized),
  conversation: ConversationId,
  name: &str,
  cx: &Context,
) -> SessionResult<String> {
  let selector = name.strip_prefix(CHILD_PREFIX).unwrap_or(name);
  let child = find_child(reader, conversation, selector, cx)
    .await
    .map_err(|error| memory_error(&error))?;
  let Some(child) = child else {
    return Ok(format!("No agent {name}."));
  };
  if child.entry.session_dir.is_empty() {
    return Ok(format!("Agent {name} has no chat yet."));
  }
  let location = SessionLocation::Durable(child.entry.session_dir.into());
  let transcript = read_main_transcript(&location, cx)
    .await
    .map_err(SessionError::other)?;
  chat_text(&transcript.entries)
}

fn integer_argument(params: &serde_json::Value, name: &str) -> SessionResult<u64> {
  params
    .get(name)
    .and_then(serde_json::Value::as_u64)
    .ok_or_else(|| SessionError::error(format!("`{name}` must be a non-negative integer")))
}

fn chat_memory(memory: Option<Memory>) -> SessionResult<Memory> {
  memory.ok_or_else(|| SessionError::error(NO_MEMORY))
}

pub(crate) fn memory_error(error: &anyhow::Error) -> SessionError {
  SessionError::error(format!("{error:#}"))
}
