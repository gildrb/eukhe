use crate::types::{message_role, MessageRole};
use eukhe_ai::utils::text::MessageContent;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_chord::json::{from_json, JsonValue};
use eukhe_core::durable::EukheSession;
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::harness::types::Agent;
use eukhe_durable::harness::{Conversation, Harness, LIVE_DOC};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{ConversationId, DocumentReaderExt};
use eukhe_types::pi_ai::{Model, UserContent};
use serde_json::Value;

use super::error::DocReadError;
use crate::worker::durable_host::wire_messages::transcript_messages_of;

/// The context the RPC handlers run their durable operations under: the
/// connection never cancels an admitted operation (the TS handlers await
/// their session calls to completion).
pub(crate) fn rpc_context() -> Context {
  BACKGROUND_CONTEXT.clone()
}

/// The `pi.live` and `pi.inbox` documents both start at their type's
/// default when absent. A present document must decode successfully.
pub(super) async fn conversation_state<T>(
  harness: &Harness,
  document: &ConversationDoc<T>,
  conversation_id: ConversationId,
  cx: &Context,
) -> Result<T, DocReadError>
where
  T: Default + serde::Serialize + serde::de::DeserializeOwned + 'static,
{
  if let Some(value) = harness.snapshot(document, conversation_id, cx).await? {
    Ok(from_json(&JsonValue::Object(value))?)
  } else {
    Ok(T::default())
  }
}

/// Whether a run is active on `conversation_id` (`pi.live.run`).
pub(crate) async fn is_busy(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> Result<bool, DocReadError> {
  Ok(
    conversation_state(harness, &LIVE_DOC, conversation_id, cx)
      .await?
      .run
      .is_some(),
  )
}

/// The active context of `conversation` as wire `AgentMessage` JSON (TS
/// `session.state.messages`).
pub(crate) async fn context_messages(
  conversation: &Conversation,
  cx: &Context,
) -> SessionResult<Vec<Value>> {
  let view = conversation
    .context(cx, eukhe_durable::harness::types::ContextOptions::default())
    .await?;
  Ok(transcript_messages_of(
    view.entries.iter().map(AsRef::as_ref),
  ))
}

/// The main conversation's resolved agent.
pub(crate) async fn main_agent(session: &EukheSession, cx: &Context) -> SessionResult<Agent> {
  session.main().agent(cx).await
}

/// The catalog model the agent's model reference names, when it resolves.
pub(crate) fn agent_model(session: &EukheSession, agent: &Agent) -> Option<Model> {
  let model = agent.model.as_ref()?;
  session
    .deps()
    .models
    .get_model(&model.provider, &model.model_id)
}

/// One queued input's text preview: its text blocks joined by a space
/// (the TS action-preview shape; images contribute nothing).
pub(crate) fn content_preview(content: &UserContent) -> String {
  content.content_text(" ").into_owned()
}

/// The concatenated text blocks of the last assistant message in
/// `messages` (TS `getLastAssistantText`); `None` without one.
pub(crate) fn last_assistant_text(messages: &[Value]) -> Option<String> {
  let message = messages
    .iter()
    .rev()
    .find(|message| message_role(message) == Some(MessageRole::Assistant))?;
  Some(
    message["content"]
      .as_array()
      .map_or_default(|blocks| crate::types::text_blocks(blocks).collect()),
  )
}

#[cfg(test)]
#[path = "reads_tests.rs"]
mod tests;
