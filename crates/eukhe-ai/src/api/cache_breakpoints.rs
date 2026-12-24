use std::sync::Arc;

use eukhe_bend::rules::cache_marks;
use eukhe_types::pi_ai::{
  AssistantContentBlock, AssistantMessage, AssistantMessageEvent, ErrorReason, JsonValue, Message,
  Model, StopReason, Usage, UserContent, UserContentBlock,
};

use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::now_ms;

#[must_use]
pub fn has_cache_breakpoint(block: &UserContentBlock) -> bool {
  match block {
    UserContentBlock::Text(text) => text.cache_breakpoint.is_some(),
    UserContentBlock::Image(_) => false,
  }
}

#[must_use]
pub fn has_assistant_cache_breakpoint(block: &AssistantContentBlock) -> bool {
  match block {
    AssistantContentBlock::Text(text) => text.cache_breakpoint.is_some(),
    AssistantContentBlock::Thinking(_) | AssistantContentBlock::ToolCall(_) => false,
  }
}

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
mod tests {
  use eukhe_types::pi_ai::{TextContent, UserMessage};
  use serde_json::json;

  use super::*;

  fn marked_user(count: usize) -> Message {
    Message::User(UserMessage {
      content: UserContent::Blocks(
        (0..count)
          .map(|index| {
            UserContentBlock::Text(TextContent {
              cache_breakpoint: Some(eukhe_types::pi_ai::CacheBreakpoint::Ephemeral),
              ..TextContent::new(format!("block {index}"))
            })
          })
          .collect(),
      ),
      timestamp: 0,
    })
  }

  #[test]
  fn counts_marked_user_text_blocks() {
    assert_eq!(
      count_cache_breakpoints(&[marked_user(2), marked_user(1)]),
      3
    );
  }

  #[test]
  fn counts_marked_assistant_text_blocks() {
    let assistant: Message = serde_json::from_value(json!({
        "role": "assistant",
        "content": [
            { "type": "text", "text": "draft" },
            { "type": "toolCall", "id": "call", "name": "read", "arguments": {} },
            { "type": "text", "text": "answer", "cacheBreakpoint": "ephemeral" },
        ],
        "api": "anthropic-messages",
        "provider": "anthropic",
        "model": "claude",
        "usage": Usage::default(),
        "stopReason": "stop",
        "timestamp": 0,
    }))
    .expect("assistant message");
    assert_eq!(count_cache_breakpoints(&[marked_user(1), assistant]), 2);
  }

  #[test]
  fn counts_placed_marks() {
    let messages = vec![json!({
        "role": "user",
        "content": [
            { "type": "text", "text": "a", "cache_control": { "type": "ephemeral" } },
            { "type": "text", "text": "b" },
        ],
    })];
    assert_eq!(placed_marks(&messages, "cache_control"), 1);
  }
}
