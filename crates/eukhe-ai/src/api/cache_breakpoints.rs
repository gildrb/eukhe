use std::sync::Arc;

use eukhe_bend::rules::cache_marks;
use eukhe_types::pi_ai::{
  AssistantContentBlock, AssistantMessage, AssistantMessageEvent, ErrorReason, JsonValue, Message,
  Model, StopReason, Usage, UserContent, UserContentBlock,
};

use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::now_ms;

/// Whether a user content block carries an explicit cache breakpoint. Only
/// text blocks can carry one.
#[must_use]
pub(crate) fn has_cache_breakpoint(block: &UserContentBlock) -> bool {
  matches!(block, UserContentBlock::Text(text) if text.cache_breakpoint.is_some())
}

/// Whether an assistant content block carries an explicit cache breakpoint.
/// Only text blocks can carry one.
#[must_use]
pub(crate) fn has_assistant_cache_breakpoint(block: &AssistantContentBlock) -> bool {
  matches!(block, AssistantContentBlock::Text(text) if text.cache_breakpoint.is_some())
}

/// Number of marked user and assistant text blocks in `messages`.
#[must_use]
pub fn count_cache_breakpoints(messages: &[Message]) -> usize {
  messages
    .iter()
    .map(|message| match message {
      Message::User(user) => match &user.content {
        UserContent::Blocks(blocks) => blocks
          .iter()
          .filter(|block| has_cache_breakpoint(block))
          .count(),
        UserContent::Text(_) => 0,
      },
      Message::Assistant(assistant) => assistant
        .content
        .iter()
        .filter(|block| has_assistant_cache_breakpoint(block))
        .count(),
      Message::System(_) | Message::ToolResult(_) => 0,
    })
    .sum()
}

/// The early error stream for a transcript that marks more text blocks
/// than one request may carry; `None` when the count fits. Providers with a
/// capped mark budget call it before they build the request.
#[must_use]
pub fn excess_breakpoints_error(
  model: &Model,
  messages: &[Message],
) -> Option<AssistantMessageEventStream> {
  cache_marks::excess(count_cache_breakpoints(messages)).map(|error_message| {
    let message = AssistantMessage {
      content: Vec::new(),
      api: model.api.clone(),
      provider: model.provider.clone(),
      model: Arc::clone(&model.id),
      response_model: None,
      response_id: None,
      provider_thinking_level: None,
      thinking_level: None,
      diagnostics: None,
      usage: Usage::default(),
      stop_reason: StopReason::Error,
      deferred: None,
      error_message: Some(error_message),
      raw_stop_reason: None,
      end_turn: None,
      timestamp: now_ms(),
      duration_ms: None,
      timing: None,
    };
    let stream = AssistantMessageEventStream::new();
    stream.push(AssistantMessageEvent::Error {
      reason: ErrorReason::Error,
      error: message,
    });
    stream
  })
}

/// The marks the converted messages carry: every content block with
/// `mark_key` (an Anthropic `cache_control` key, a Bedrock `cachePoint`
/// block). These are the marked blocks and the end mark, so a marked block
/// that ends the request counts once. The optional marks take the slots
/// `eukhe_bend::rules::cache_marks::grant` leaves after them.
#[must_use]
pub fn placed_marks(messages: &[JsonValue], mark_key: &str) -> usize {
  messages
    .iter()
    .filter_map(|message| message.get("content").and_then(JsonValue::as_array))
    .flatten()
    .filter(|block| block.get(mark_key).is_some())
    .count()
}

#[cfg(test)]
#[path = "cache_breakpoints_tests.rs"]
mod tests;
