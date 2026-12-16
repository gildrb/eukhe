//! Text helpers over raw wire messages.
//!
//! Message payloads are carried as raw JSON (`serde_json::Value`) so the daemon
//! stays forward-compatible with the agent-loop lane's message evolution while
//! text helpers cover everything the session store and UI need.

use serde_json::Value;

/// Extract the text of a message content field (string or content blocks).
#[must_use]
pub fn message_text(message: &Value) -> String {
    content_to_text(&message["content"])
}

#[must_use]
pub fn content_to_text(content: &Value) -> String {
    join_parts(content_parts(content).into_iter().flatten(), ' ').unwrap_or_default()
}

pub(crate) fn text_blocks(blocks: &[Value]) -> impl Iterator<Item = &str> {
    blocks
        .iter()
        .filter(|block| BlockKind::of(block) == BlockKind::Text)
        .filter_map(|block| block["text"].as_str())
}

/// An empty string or block list is valid content; other shapes are absent.
pub(crate) fn content_parts(content: &Value) -> Option<impl Iterator<Item = &str>> {
    let (plain, blocks) = match content {
        Value::String(text) => (Some(text.as_str()), &[][..]),
        Value::Array(blocks) => (None, blocks.as_slice()),
        _ => return None,
    };
    Some(plain.into_iter().chain(text_blocks(blocks)))
}

pub(crate) fn join_parts<'a>(
    mut parts: impl Iterator<Item = &'a str>,
    separator: char,
) -> Option<String> {
    let mut text = parts.next()?.to_owned();
    for part in parts {
        text.push(separator);
        text.push_str(part);
    }
    Some(text)
}

/// Keep exactly `max` scalars when they fit. Only a further scalar costs the ellipsis.
pub(crate) fn compact_preview<'a>(parts: impl IntoIterator<Item = &'a str>, max: usize) -> String {
    const ELLIPSIS: &str = "...";
    let mut text = String::with_capacity(max);
    let mut remaining = max;
    for part in parts {
        let mut separator = !text.is_empty();
        for ch in part.chars() {
            if ch.is_whitespace() {
                separator = !text.is_empty();
                continue;
            }
            let width = 1 + usize::from(separator);
            if width > remaining {
                // A pending space can leave one of the ellipsis slots free.
                for _ in remaining..ELLIPSIS.len() {
                    text.pop();
                }
                text.truncate(text.trim_end().len());
                text.push_str(ELLIPSIS);
                return text;
            }
            if separator {
                text.push(' ');
                separator = false;
            }
            text.push(ch);
            remaining -= width;
        }
    }
    text
}

/// A wire message's `role`, parsed off the raw message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageRole {
    User,
    Assistant,
    ToolResult,
    Custom,
    /// Any other role string.
    Other,
}

impl MessageRole {
    #[must_use]
    pub fn parse(role: &str) -> Self {
        match role {
            "user" => Self::User,
            "assistant" => Self::Assistant,
            "toolResult" => Self::ToolResult,
            "custom" => Self::Custom,
            _ => Self::Other,
        }
    }
}

/// The message's role; `None` when `role` is absent or not a string.
pub fn message_role(message: &Value) -> Option<MessageRole> {
    message
        .get("role")
        .and_then(Value::as_str)
        .map(MessageRole::parse)
}

/// A content block's `type`, parsed off the raw block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    Text,
    Thinking,
    Image,
    ToolCall,
    /// Any other type, or none.
    Other,
}

impl BlockKind {
    #[must_use]
    pub fn of(block: &Value) -> Self {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => Self::Text,
            Some("thinking") => Self::Thinking,
            Some("image") => Self::Image,
            Some("toolCall") => Self::ToolCall,
            Some(_) | None => Self::Other,
        }
    }
}

pub fn message_timestamp_ms(message: &Value) -> Option<u64> {
    message.get("timestamp").and_then(Value::as_u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extracts_text_from_content_blocks() {
        let message = json!({
            "role": "user",
            "content": [{"type": "text", "text": "hello "}, {"type": "image"}, {"type": "text", "text": "world"}],
        });
        assert_eq!(message_text(&message), "hello  world");
        assert_eq!(message_role(&message), Some(MessageRole::User));
    }
}
