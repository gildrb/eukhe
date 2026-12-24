mod js_json;
mod partial;
mod relaxed;

use std::borrow::Cow;

use eukhe_types::pi_ai::{JsonObject, JsonValue};

pub(crate) use js_json::parse as js_json_parse;
pub use js_json::JsonSyntaxError;

use crate::utils::js::js_trim;

const SIMPLE_ESCAPES: [(u8, char); 8] = [
  (b'"', '"'),
  (b'\\', '\\'),
  (b'/', '/'),
  (b'b', '\u{0008}'),
  (b'f', '\u{000C}'),
  (b'n', '\n'),
  (b'r', '\r'),
  (b't', '\t'),
];

fn simple_escape(byte: u8) -> Option<char> {
  const DECODED: [Option<char>; 256] = {
    let mut table = [None; 256];
    let mut index = 0;
    while index < SIMPLE_ESCAPES.len() {
      let (escape, decoded) = SIMPLE_ESCAPES[index];
      table[escape as usize] = Some(decoded);
      index += 1;
    }
    table
  };
  DECODED[usize::from(byte)]
}

fn unicode_escape(bytes: &[u8], start: usize) -> Result<(char, usize), usize> {
  fn hex4(bytes: &[u8], start: usize) -> Result<u16, usize> {
    let mut unit = 0u16;
    for index in start..start + 4 {
      let digit = bytes
        .get(index)
        .and_then(|byte| char::from(*byte).to_digit(16))
        .and_then(|digit| u16::try_from(digit).ok())
        .ok_or(index)?;
      unit = (unit << 4) | digit;
    }
    Ok(unit)
  }

  let unit = hex4(bytes, start)?;
  let end = start + 4;
  if (0xD800..0xDC00).contains(&unit) && bytes[end..].starts_with(b"\\u") {
    if let Some(low) = hex4(bytes, end + 2)
      .ok()
      .filter(|low| (0xDC00..0xE000).contains(low))
    {
      let code = 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
      return Ok((
        char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER),
        end + 6,
      ));
    }
  }
  Ok((
    char::from_u32(u32::from(unit)).unwrap_or(char::REPLACEMENT_CHARACTER),
    end,
  ))
}

fn push_escaped_control(byte: u8, repaired: &mut Vec<u8>) {
  let character = char::from(byte);
  if let Some((escape, _)) = SIMPLE_ESCAPES.iter().find(|(_, value)| *value == character) {
    repaired.extend_from_slice(&[b'\\', *escape]);
  } else {
    repaired.extend_from_slice(format!("\\u{byte:04x}").as_bytes());
  }
}

fn splice<'a>(
  repaired: &'a mut Option<Vec<u8>>,
  bytes: &[u8],
  copied: &mut usize,
  at: usize,
) -> &'a mut Vec<u8> {
  let out = repaired.get_or_insert_with(|| Vec::with_capacity(bytes.len() + 8));
  out.extend_from_slice(&bytes[*copied..at]);
  *copied = at + 1;
  out
}

#[must_use]
pub fn repair_json(json: &str) -> Cow<'_, str> {
  let bytes = json.as_bytes();
  let mut repaired = None;
  let mut copied = 0;
  let mut in_string = false;
  let mut index = 0;
  while index < bytes.len() {
    let byte = bytes[index];
    if !in_string || byte == b'"' {
      in_string ^= byte == b'"';
      index += 1;
      continue;
    }
    if byte == b'\\' {
      if bytes
        .get(index + 1)
        .is_some_and(|&next| next == b'u' || simple_escape(next).is_some())
      {
        index += 2;
      } else {
        splice(&mut repaired, bytes, &mut copied, index).extend_from_slice(b"\\\\");
        index += 1;
      }
      continue;
    }
    if byte <= 0x1F {
      push_escaped_control(byte, splice(&mut repaired, bytes, &mut copied, index));
    }
    index += 1;
  }
  let Some(mut repaired) = repaired else {
    return Cow::Borrowed(json);
  };
  repaired.extend_from_slice(&bytes[copied..]);
  Cow::Owned(
    String::from_utf8(repaired)
      .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()),
  )
}

/// # Errors
pub fn json_parse(text: &str) -> Result<JsonValue, JsonSyntaxError> {
  js_json::parse(text)
}

/// # Errors
pub fn parse_json_with_repair(json: &str) -> Result<JsonValue, JsonSyntaxError> {
  js_json::parse(json)
    .or_else(|error| match repair_json(json) {
      Cow::Borrowed(_) => Err(error),
      Cow::Owned(repaired) => js_json::parse(&repaired),
    })
    .or_else(|error| relaxed::parse(json).ok_or(error))
}

pub const PARSE_ERROR_KEY: &str = "__parseError";

pub const RAW_JSON_KEY: &str = "__rawJson";

pub const INVALID_ARGUMENTS_RAW_LIMIT: usize = 512;

#[must_use]
pub fn parse_tool_call_arguments(json: Option<&str>) -> JsonObject {
  let Some(json) = json.filter(|json| !js_trim(json).is_empty()) else {
    return JsonObject::new();
  };
  let error = match parse_json_with_repair(json) {
    Ok(JsonValue::Object(object)) => return object,
    Ok(
      JsonValue::Array(_)
      | JsonValue::String(_)
      | JsonValue::Number(_)
      | JsonValue::Bool(_)
      | JsonValue::Null,
    ) => "Tool call arguments are not a JSON object".to_owned(),
    Err(error) => error.message,
  };
  let raw = match json.char_indices().nth(INVALID_ARGUMENTS_RAW_LIMIT) {
    Some((cut, _)) => {
      let (kept, dropped) = json.split_at(cut);
      let dropped = dropped.chars().count();
      format!("{kept}… [truncated {dropped} chars]")
    }
    None => json.to_owned(),
  };
  JsonObject::from_iter([
    (PARSE_ERROR_KEY.to_owned(), JsonValue::String(error)),
    (RAW_JSON_KEY.to_owned(), JsonValue::String(raw)),
  ])
}

fn may_be_complete(json: &str) -> bool {
  let trimmed = json.trim_matches([' ', '\t', '\n', '\r']).as_bytes();
  match trimmed.first() {
    Some(b'{') => trimmed.last() == Some(&b'}'),
    Some(b'[') => trimmed.last() == Some(&b']'),
    Some(b'"') => trimmed.len() > 1 && trimmed.last() == Some(&b'"'),
    Some(_) | None => true,
  }
}

#[must_use]
pub fn parse_streaming_json(partial_json: Option<&str>) -> JsonValue {
  let Some(partial_json) = partial_json.filter(|json| !js_trim(json).is_empty()) else {
    return JsonValue::Object(JsonObject::new());
  };
  let strict = may_be_complete(partial_json)
    .then(|| parse_json_with_repair(partial_json))
    .and_then(Result::ok);
  strict.unwrap_or_else(|| {
    let recovered = partial::parse(partial_json).or_else(|error| match repair_json(partial_json) {
      Cow::Borrowed(_) => Err(error),
      Cow::Owned(repaired) => partial::parse(&repaired),
    });
    match recovered {
      Ok(JsonValue::Null) | Err(_) => JsonValue::Object(JsonObject::new()),
      Ok(value) => value,
    }
  })
}

#[must_use]
pub fn parse_streaming_json_object(partial_json: Option<&str>) -> JsonObject {
  match parse_streaming_json(partial_json) {
    JsonValue::Object(object) => object,
    JsonValue::Null
    | JsonValue::Bool(_)
    | JsonValue::Number(_)
    | JsonValue::String(_)
    | JsonValue::Array(_) => JsonObject::new(),
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;

  #[test]
  fn repairs_control_characters_and_invalid_escapes() {
    assert_eq!(repair_json("{\"a\":\"x\ny\"}"), "{\"a\":\"x\\ny\"}");
    assert_eq!(repair_json(r#"{"a":"C:\path"}"#), r#"{"a":"C:\\path"}"#);
    assert_eq!(repair_json(r#"{"a":"\u00e9\q"}"#), r#"{"a":"\u00e9\\q"}"#);
    assert_eq!(repair_json("\"\u{1}\""), "\"\\u0001\"");
    assert_eq!(repair_json("\"ab\\"), "\"ab\\\\");
    assert_eq!(
      parse_json_with_repair(r#"{"a":"C:\path"}"#).unwrap(),
      json!({"a": "C:\\path"})
    );
  }

  #[test]
  fn parses_streaming_json() {
    assert_eq!(parse_streaming_json(None), json!({}));
    assert_eq!(parse_streaming_json(Some("  ")), json!({}));
    assert_eq!(
      parse_streaming_json(Some(r#"{"path": "a.t"#)),
      json!({"path": "a.t"})
    );
    assert_eq!(parse_streaming_json(Some("null")), JsonValue::Null);
    assert_eq!(parse_streaming_json_object(Some("[1]")), JsonObject::new());
  }

  #[test]
  fn repairs_the_relaxed_dialect_after_the_strict_parses() {
    assert_eq!(
      parse_json_with_repair("{'path': 'a.rs', case: True, skip: None,}"),
      Ok(json!({"path": "a.rs", "case": true, "skip": null}))
    );
    assert_eq!(
      parse_json_with_repair(r#"{"a": 1"#),
      Err(JsonSyntaxError {
        message: "Expected ',' or '}' after property value in JSON at position 7 (line 1 column 8)"
          .to_owned()
      })
    );
  }

  #[test]
  fn final_tool_call_arguments_keep_the_parse_error_and_the_raw_text() {
    let invalid = |error: &str, raw: &str| {
      JsonObject::from_iter([
        (PARSE_ERROR_KEY.to_owned(), json!(error)),
        (RAW_JSON_KEY.to_owned(), json!(raw)),
      ])
    };
    assert_eq!(parse_tool_call_arguments(None), JsonObject::new());
    assert_eq!(parse_tool_call_arguments(Some(" \n")), JsonObject::new());
    assert_eq!(
      parse_tool_call_arguments(Some("{path: 'a.rs'}")),
      JsonObject::from_iter([("path".to_owned(), json!("a.rs"))])
    );
    assert_eq!(
      parse_streaming_json_object(Some(r#"{"path": "a.rs", "text": "x"#)),
      JsonObject::from_iter([
        ("path".to_owned(), json!("a.rs")),
        ("text".to_owned(), json!("x")),
      ])
    );
    assert_eq!(
      parse_tool_call_arguments(Some(r#"{"path": "a.rs", "text": "x"#)),
      invalid(
        "Unterminated string in JSON at position 27 (line 1 column 28)",
        r#"{"path": "a.rs", "text": "x"#
      )
    );
    assert_eq!(
      parse_tool_call_arguments(Some("[1]")),
      invalid("Tool call arguments are not a JSON object", "[1]")
    );
    let long = format!("{{\"text\": \"{}", "é".repeat(600));
    assert_eq!(
      parse_tool_call_arguments(Some(&long)),
      invalid(
        "Unterminated string in JSON at position 610 (line 1 column 611)",
        &format!("{}… [truncated 98 chars]", &long[..long.len() - 196])
      )
    );
  }
}
