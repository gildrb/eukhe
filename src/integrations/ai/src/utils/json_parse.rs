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
      let Some(digit) = bytes
        .get(index)
        .and_then(|byte| char::from(*byte).to_digit(16))
        .and_then(|digit| u16::try_from(digit).ok())
      else {
        return Err(::core::convert::Into::into(index));
      };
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

/// Parse `json`, retrying once on its repaired text when repair changes it.
fn parse_with_repair_once<T, E>(json: &str, parse: impl Fn(&str) -> Result<T, E>) -> Result<T, E> {
  parse(json).or_else(|error| match repair_json(json) {
    Cow::Borrowed(_) => Err(error),
    Cow::Owned(repaired) => parse(&repaired),
  })
}

/// `JSON.parse(json)`, retried once on the repaired text when repair changes
/// it, then read in the relaxed dialect of omp's `parseJsonWithRepair`
/// (`packages/utils/src/json-parse.ts:296-302`): single quotes, unquoted
/// keys, comments, Python literals, stray commas, barewords. Truncated input
/// and trailing characters are rejected.
///
/// # Errors
pub fn parse_json_with_repair(json: &str) -> Result<JsonValue, JsonSyntaxError> {
  parse_with_repair_once(json, js_json::parse).or_else(|error| relaxed::parse(json).ok_or(error))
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
  // Bounded like omp's `boundRawToolArguments`.
  let raw = json
    .char_indices()
    .nth(INVALID_ARGUMENTS_RAW_LIMIT)
    .map_or_else(
      || json.to_owned(),
      |(cut, _)| {
        let (kept, dropped) = json.split_at(cut);
        let dropped = dropped.chars().count();
        format!("{kept}… [truncated {dropped} chars]")
      },
    );
  JsonObject::from_iter([
    (PARSE_ERROR_KEY.to_owned(), JsonValue::String(error)),
    (RAW_JSON_KEY.to_owned(), JsonValue::String(raw)),
  ])
}

fn may_be_complete(json: &str) -> bool {
  let trimmed = json.trim_matches([' ', '\t', '\n', '\r']).as_bytes();
  if trimmed.first() == Some(&b'{') {
    trimmed.last() == Some(&b'}')
  } else if trimmed.first() == Some(&b'[') {
    trimmed.last() == Some(&b']')
  } else if trimmed.first() == Some(&b'"') {
    trimmed.len() > 1 && trimmed.last() == Some(&b'"')
  } else {
    true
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
    parse_with_repair_once(partial_json, partial::parse)
      .ok()
      .filter(|value| !value.is_null())
      .unwrap_or_else(|| JsonValue::Object(JsonObject::new()))
  })
}

#[must_use]
pub fn parse_streaming_json_object(partial_json: Option<&str>) -> JsonObject {
  if let JsonValue::Object(object) = parse_streaming_json(partial_json) {
    object
  } else {
    JsonObject::new()
  }
}

#[cfg(test)]
#[path = "json_parse_tests.rs"]
mod tests;
