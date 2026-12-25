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
