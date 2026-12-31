use super::number::write_js_number;
use super::{JsonObject, JsonValue};

pub fn write_json(out: &mut String, value: &JsonValue) {
  match value {
    JsonValue::Null => out.push_str("null"),
    JsonValue::Bool(true) => out.push_str("true"),
    JsonValue::Bool(false) => out.push_str("false"),
    JsonValue::Number(number) => write_js_number(out, number.get()),
    JsonValue::String(text) => write_json_string(out, text),
    JsonValue::Array(items) => {
      out.push('[');
      for (index, item) in items.iter().enumerate() {
        if index > 0 {
          out.push(',');
        }
        write_json(out, item);
      }
      out.push(']');
    }
    JsonValue::Object(object) => write_object(out, object),
  }
}

pub(crate) fn write_object(out: &mut String, object: &JsonObject) {
  out.push('{');
  for (index, (key, value)) in object.iter().enumerate() {
    if index > 0 {
      out.push(',');
    }
    write_json_string(out, key);
    out.push(':');
    write_json(out, value);
  }
  out.push('}');
}

fn escape_mask(block: &[u8]) -> u16 {
  block.iter().enumerate().fold(0, |mask, (i, &byte)| {
    let bit = u16::from(byte < b' ') | u16::from(byte == b'"') | u16::from(byte == b'\\');
    mask | (bit << i)
  })
}

pub fn write_json_string(out: &mut String, text: &str) {
  const WIDTH: usize = u16::BITS as usize;
  const HEX: &[u8; 16] = b"0123456789abcdef";
  out.reserve(text.len() + 2);
  out.push('"');
  let bytes = text.as_bytes();
  let (blocks, tail) = bytes.as_chunks::<WIDTH>();
  let masks = blocks
    .iter()
    .map(|block| escape_mask(block))
    .chain(std::iter::once_with(|| escape_mask(tail)));
  let mut start = 0;
  for (index, mut mask) in masks.enumerate() {
    while mask != 0 {
      let at = index * WIDTH + mask.trailing_zeros() as usize;
      mask &= mask - 1;
      match at - start {
        0 => {}
        1 => out.push(char::from(bytes[start])),
        2 => out.push_str(&text[start..start + 2]),
        _ => out.push_str(&text[start..at]),
      }
      start = at + 1;
      match bytes[at] {
        b'"' => out.push_str("\\\""),
        b'\\' => out.push_str("\\\\"),
        b'\x08' => out.push_str("\\b"),
        b'\x0c' => out.push_str("\\f"),
        b'\n' => out.push_str("\\n"),
        b'\r' => out.push_str("\\r"),
        b'\t' => out.push_str("\\t"),
        byte => {
          out.push_str("\\u00");
          out.push(char::from(HEX[usize::from(byte >> 4)]));
          out.push(char::from(HEX[usize::from(byte & 15)]));
        }
      }
    }
  }
  out.push_str(&text[start..]);
  out.push('"');
}

pub(crate) fn js_string(value: &JsonValue) -> String {
  let mut out = String::new();
  write_js_string(&mut out, value, /*top_level*/ true);
  out
}

fn write_js_string(out: &mut String, value: &JsonValue, top_level: bool) {
  match value {
    JsonValue::Null if top_level => out.push_str("null"),
    JsonValue::Null => {}
    JsonValue::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
    JsonValue::Number(number) => write_js_number(out, number.get()),
    JsonValue::String(text) => out.push_str(text),
    JsonValue::Array(items) => {
      for (index, item) in items.iter().enumerate() {
        if index > 0 {
          out.push(',');
        }
        write_js_string(out, item, /*top_level*/ false);
      }
    }
    JsonValue::Object(_) => out.push_str("[object Object]"),
  }
}
