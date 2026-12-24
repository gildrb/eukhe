use crate::types::BlockKind;
use eukhe_durable::harness::types::WhenBusy;
use eukhe_types::pi_ai::{ImageContent, TextContent, UserContent, UserContentBlock};
use serde_json::{json, Map, Value};

use super::error::RpcCommandError;

#[derive(Debug, Clone, PartialEq)]
pub enum ResponseData {
  Absent,
  Present(Value),
}

impl ResponseData {
  pub(super) fn serialized(reply: impl serde::Serialize) -> Result<Self, RpcCommandError> {
    Ok(Self::Present(serde_json::to_value(reply)?))
  }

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

#[must_use]
pub fn success(id: Option<&Value>, command: &str, data: ResponseData) -> Value {
  let mut object = response_header(id, command);
  object.insert("success".to_string(), json!(true));
  if let ResponseData::Present(data) = data {
    object.insert("data".to_string(), data);
  }
  Value::Object(object)
}

#[must_use]
pub fn error(id: Option<&Value>, command: &str, message: &str) -> Value {
  let mut object = response_header(id, command);
  object.insert("success".to_string(), json!(false));
  object.insert("error".to_string(), json!(message));
  Value::Object(object)
}

#[derive(Debug, Clone)]
pub struct RpcCommand {
  pub id: Option<Value>,
  pub command: String,
  pub payload: Value,
}

#[derive(Debug, Clone)]
pub enum ParsedLine {
  Command(RpcCommand),
  ParseError(Value),
}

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

#[must_use]
pub fn command_streaming_behavior(payload: &Value) -> Option<WhenBusy> {
  match payload.get("streamingBehavior").and_then(Value::as_str) {
    Some("steer") => Some(WhenBusy::Steer),
    Some("followUp") => Some(WhenBusy::FollowUp),
    _ => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn success_absent_data_omits_the_key() {
    let response = success(None, "prompt", ResponseData::Absent);
    assert_eq!(response["type"], "response");
    assert_eq!(response["command"], "prompt");
    assert_eq!(response["success"], true);
    assert!(response.get("data").is_none(), "absent data omits the key");
    assert!(response.get("id").is_none(), "absent id omits the key");
  }

  #[test]
  fn success_null_data_keeps_the_key() {
    let response = success(
      Some(&json!("cmd-1")),
      "cycle_model",
      ResponseData::Present(Value::Null),
    );
    assert_eq!(response["id"], "cmd-1");
    assert_eq!(response["data"], Value::Null, "null data keeps the key");
  }

  #[test]
  fn parse_errors_carry_the_ts_prefix() {
    match parse_line("{nope") {
      ParsedLine::ParseError(response) => {
        assert_eq!(response["command"], "parse");
        assert_eq!(response["success"], false);
        assert!(
          response["error"]
            .as_str()
            .unwrap()
            .starts_with("Failed to parse command:"),
          "the TS error prefix is the contract"
        );
      }
      other @ ParsedLine::Command(_) => panic!("expected a parse error, got {other:?}"),
    }
    match parse_line("[1, 2]") {
      ParsedLine::ParseError(response) => {
        assert_eq!(
          response["error"],
          "Invalid command: expected an object with a string type"
        );
      }
      other @ ParsedLine::Command(_) => panic!("expected a parse error, got {other:?}"),
    }
  }

  #[test]
  fn commands_parse_with_id_echo() {
    let ParsedLine::Command(command) = parse_line(
      r#"{"id": "q1", "type": "prompt", "message": "hi", "streamingBehavior": "steer"}"#,
    ) else {
      panic!("expected a command");
    };
    assert_eq!(command.id, Some(json!("q1")));
    assert_eq!(command.command, "prompt");
    assert_eq!(
      command_streaming_behavior(&command.payload),
      Some(WhenBusy::Steer)
    );
  }

  #[test]
  fn images_follow_the_text_block() {
    let payload = json!({
        "images": [
            { "type": "image", "data": "aGk=", "mimeType": "image/png" },
            { "type": "image", "data": "bm8=" },
        ],
    });
    let content = command_content("look", command_images(&payload));
    assert_eq!(
      serde_json::to_value(&content).unwrap(),
      json!([
          { "type": "text", "text": "look" },
          { "type": "image", "data": "aGk=", "mimeType": "image/png" },
      ])
    );
    assert_eq!(
      command_content("plain", Vec::new()),
      UserContent::Text("plain".to_string())
    );
  }
}
