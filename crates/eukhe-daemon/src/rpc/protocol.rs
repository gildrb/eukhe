use crate::types::BlockKind;
use eukhe_durable::harness::types::WhenBusy;
use eukhe_types::pi_ai::{ImageContent, TextContent, UserContent, UserContentBlock};
use serde_json::{json, Map, Value};

use super::error::RpcCommandError;

/// The RPC response data channel: absent (key omitted) or present
/// (possibly JSON null).
#[derive(Debug, Clone, PartialEq)]
pub enum ResponseData {
  Absent,
  Present(Value),
}

impl ResponseData {
  /// Encode a typed reply without losing a serialization error or a JSON null.
  pub(super) fn serialized(reply: impl serde::Serialize) -> Result<Self, RpcCommandError> {
    Ok(Self::Present(serde_json::to_value(reply)?))
  }

  /// Wrap an already projected list without serializing its rows again.
  pub(super) fn list(key: &str, rows: Vec<Value>) -> Self {
    let mut object = Map::new();
    object.insert(key.to_owned(), Value::Array(rows));
    Self::Present(Value::Object(object))
  }

  pub(super) fn session_changed() -> Self {
    Self::Present(json!({ "cancelled": false }))
  }
}

impl From<Value> for ResponseData {
  fn from(value: Value) -> Self {
    ResponseData::Present(value)
  }
}

fn response_header(id: Option<&Value>, command: &str) -> Map<String, Value> {
  let mut object = Map::new();
  if let Some(id) = id {
    object.insert("id".to_string(), id.clone());
  }
  object.insert("type".to_string(), json!("response"));
  object.insert("command".to_string(), json!(command));
  object
}

/// A success response in the TS key order (`id`, `type`, `command`,
/// `success`, `data`): `id` and `data` are omitted when absent, exactly
/// like the TS object literals under `JSON.stringify`.
#[must_use]
pub fn success(id: Option<&Value>, command: &str, data: ResponseData) -> Value {
  let mut object = response_header(id, command);
  object.insert("success".to_string(), json!(true));
  if let ResponseData::Present(data) = data {
    object.insert("data".to_string(), data);
  }
  Value::Object(object)
}

/// An error response: `id` echoed when the command carried one, the
/// TS error text under `error`.
#[must_use]
pub fn error(id: Option<&Value>, command: &str, message: &str) -> Value {
  let mut object = response_header(id, command);
  object.insert("success".to_string(), json!(false));
  object.insert("error".to_string(), json!(message));
  Value::Object(object)
}

/// One parsed inbound command: the echo `id`, the `type`, and the raw
/// payload (every handler reads its fields from it, TS-loose).
#[derive(Debug, Clone)]
pub struct RpcCommand {
  pub id: Option<Value>,
  pub command: String,
  pub payload: Value,
}

/// What one stdin line parsed into.
#[derive(Debug, Clone)]
pub enum ParsedLine {
  Command(RpcCommand),
  /// The frame failed the JSON or shape parse: the protocol error
  /// response to answer with.
  ParseError(Value),
}

/// Parse one stdin line the way `runRpcModeWithConnectionInternal`'s
/// `handleInputLine` does.
#[must_use]
pub fn parse_line(line: &str) -> ParsedLine {
  let trimmed = line.trim();
  let parsed: Value = match serde_json::from_str(trimmed) {
    Ok(value) => value,
    Err(parse_error) => {
      return ParsedLine::ParseError(error(
        None,
        "parse",
        &format!("Failed to parse command: {parse_error}"),
      ));
    }
  };
  let Some(Value::String(command)) = parsed.get("type") else {
    return ParsedLine::ParseError(error(
      None,
      "parse",
      "Invalid command: expected an object with a string type",
    ));
  };
  ParsedLine::Command(RpcCommand {
    id: parsed.get("id").filter(|id| !id.is_null()).cloned(),
    command: command.clone(),
    payload: parsed,
  })
}

/// The image attachment of a prompt-family command (TS `ImageContent`:
/// `{type: "image", data, mimeType}`); entries without payload data or
/// a mime type are dropped, not failed.
#[must_use]
pub fn command_images(payload: &Value) -> Vec<ImageContent> {
  let Some(images) = payload.get("images").and_then(Value::as_array) else {
    return Vec::new();
  };
  images
    .iter()
    .filter_map(|image| {
      if BlockKind::of(image) != BlockKind::Image {
        return None;
      }
      let data = image.get("data").and_then(Value::as_str)?;
      let mime_type = image.get("mimeType").and_then(Value::as_str)?;
      Some(ImageContent {
        data: data.to_string(),
        mime_type: mime_type.to_string(),
      })
    })
    .collect()
}

/// The user input of a prompt-family command: the text alone, or the text
/// block followed by the image blocks (TS `{role: "user", content: [text,
/// ...images]}`).
#[must_use]
pub fn command_content(text: &str, images: Vec<ImageContent>) -> UserContent {
  if images.is_empty() {
    return UserContent::Text(text.to_string());
  }
  let mut blocks = Vec::with_capacity(images.len() + 1);
  blocks.push(UserContentBlock::Text(TextContent::new(text)));
  blocks.extend(images.into_iter().map(UserContentBlock::Image));
  UserContent::Blocks(blocks)
}

/// The `streamingBehavior` of a prompt command: `"steer"` or `"followUp"`.
#[must_use]
pub fn command_streaming_behavior(payload: &Value) -> Option<WhenBusy> {
  match payload.get("streamingBehavior").and_then(Value::as_str) {
    Some("steer") => Some(WhenBusy::Steer),
    Some("followUp") => Some(WhenBusy::FollowUp),
    _ => None,
  }
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
