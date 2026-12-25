use crate::types::{content_parts, message_role, BlockKind, MessageRole};
use std::path::Path;

use serde_json::Value;

use super::types::{AcpSessionUpdate, TextBlock};
use super::wire_events::{completed_tool_call, tool_call_start, tool_result_text};

/// The updates that replay `messages` (the `get_messages` rows, oldest
/// first) of a session that runs in `cwd`.
pub(super) fn replay_updates(messages: &[Value], cwd: &Path) -> Vec<AcpSessionUpdate> {
  messages
    .iter()
    .enumerate()
    .flat_map(|(index, message)| message_updates(index, message, cwd))
    .collect()
}

/// One history row's updates: a user message's text, an assistant
/// message's text, thinking and tool calls, a tool result's end.
fn message_updates(index: usize, message: &Value, cwd: &Path) -> Vec<AcpSessionUpdate> {
  match message_role(message) {
    Some(MessageRole::User) => content_parts(&message["content"])
      .into_iter()
      .flatten()
      .map(|text| AcpSessionUpdate::UserMessageChunk {
        content: TextBlock::new(text),
      })
      .collect(),
    Some(MessageRole::Assistant) => assistant_updates(index, message, cwd),
    Some(MessageRole::ToolResult) => tool_result_update(message).into_iter().collect(),
    Some(MessageRole::Custom | MessageRole::Other) | None => Vec::new(),
  }
}

fn assistant_updates(index: usize, message: &Value, cwd: &Path) -> Vec<AcpSessionUpdate> {
  let message_id = format!("eukhe-history-{index}");
  message
    .get("content")
    .and_then(Value::as_array)
    .map_or_default(|blocks| {
      blocks
        .iter()
        .filter_map(|block| assistant_block(&message_id, block, cwd))
        .collect()
    })
}

fn assistant_block(message_id: &str, block: &Value, cwd: &Path) -> Option<AcpSessionUpdate> {
  let text = |key: &str| {
    block
      .get(key)
      .and_then(Value::as_str)
      .filter(|text| !text.is_empty())
      .map(TextBlock::new)
  };
  match BlockKind::of(block) {
    BlockKind::Text => Some(AcpSessionUpdate::AgentMessageChunk {
      message_id: message_id.to_string(),
      content: text("text")?,
    }),
    BlockKind::Thinking => Some(AcpSessionUpdate::AgentThoughtChunk {
      message_id: message_id.to_string(),
      content: text("thinking")?,
    }),
    BlockKind::ToolCall => Some(AcpSessionUpdate::ToolCall(tool_call_start(
      block.get("id").and_then(Value::as_str)?.to_string(),
      block
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default(),
      block.get("arguments").cloned().unwrap_or(Value::Null),
      cwd,
    ))),
    BlockKind::Image | BlockKind::Other => None,
  }
}

/// A tool result: its call's end, with the call's output.
fn tool_result_update(message: &Value) -> Option<AcpSessionUpdate> {
  Some(completed_tool_call(
    message["toolCallId"].as_str()?.to_string(),
    message,
    tool_result_text(Some(message)),
    /*partial*/ None,
    /*rich*/ None,
  ))
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
