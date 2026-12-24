use eukhe_types::pi_ai::{JsonObject, JsonValue};

use crate::utils::text::join_with;

#[must_use]
pub(crate) fn js_truthy(value: &JsonValue) -> bool {
  match value {
    JsonValue::Null => false,
    JsonValue::Bool(flag) => *flag,
    JsonValue::Number(number) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
    JsonValue::String(text) => !text.is_empty(),
    JsonValue::Array(_) | JsonValue::Object(_) => true,
  }
}

#[must_use]
pub(crate) const fn is_js_whitespace(c: char) -> bool {
  matches!(
    c,
    '\t' | '\n' | '\u{000B}' | '\u{000C}' | '\r' | ' ' | '\u{00A0}' | '\u{1680}' | '\u{2000}'
      ..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}' | '\u{FEFF}'
  )
}

#[must_use]
pub(crate) fn js_trim(text: &str) -> &str {
  text.trim_matches(is_js_whitespace)
}

pub(crate) fn number_with_radix(text: &str, parse_radix: impl FnOnce(&str, u32) -> f64) -> f64 {
  let trimmed = js_trim(text);
  match trimmed.as_bytes() {
    b"" => 0.0,
    b"Infinity" | b"+Infinity" => f64::INFINITY,
    b"-Infinity" => f64::NEG_INFINITY,
    [b'0', b'x' | b'X', _, ..] => parse_radix(&trimmed[2..], 16),
    [b'0', b'o' | b'O', _, ..] => parse_radix(&trimmed[2..], 8),
    [b'0', b'b' | b'B', _, ..] => parse_radix(&trimmed[2..], 2),
    _ if trimmed.contains(['i', 'I', 'n', 'N']) => f64::NAN,
    _ => trimmed.parse().unwrap_or(f64::NAN),
  }
}

#[must_use]
pub(crate) fn utf16_len(text: &str) -> usize {
  text.chars().map(char::len_utf16).sum()
}
#[must_use]
pub(crate) fn js_parse_float(text: &str) -> f64 {
  decimal_prefix(text.trim_start_matches(is_js_whitespace))
}

pub(crate) fn decimal_prefix(text: &str) -> f64 {
  let bytes = text.as_bytes();
  let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
  if text[end..].starts_with("Infinity") {
    return if bytes.first() == Some(&b'-') {
      f64::NEG_INFINITY
    } else {
      f64::INFINITY
    };
  }
  let integer_start = end;
  end = scan_digits(bytes, end);
  if bytes.get(end) == Some(&b'.') {
    end = scan_digits(bytes, end + 1);
  }
  if end == integer_start || &text[integer_start..end] == "." {
    return f64::NAN;
  }
  if matches!(bytes.get(end), Some(b'e' | b'E')) {
    let exponent_digits = end + 1 + usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
    let exponent_end = scan_digits(bytes, exponent_digits);
    if exponent_end > exponent_digits {
      end = exponent_end;
    }
  }
  text[..end].parse().unwrap_or(f64::NAN)
}

fn scan_digits(bytes: &[u8], start: usize) -> usize {
  start
    + bytes[start..]
      .iter()
      .position(|byte| !byte.is_ascii_digit())
      .unwrap_or(bytes.len() - start)
}

const MAX_EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;

#[must_use]
pub(crate) fn js_number_value(number: f64) -> JsonValue {
  if !number.is_finite() {
    return JsonValue::Null;
  }
  if number.fract() == 0.0 && number.abs() < MAX_EXACT_INTEGER {
    // The guard proves the conversion exact: whole value, |v| < 2^53.
    #[allow(clippy::cast_possible_truncation)]
    return JsonValue::from(number as i64);
  }
  serde_json::Number::from_f64(number).map_or(JsonValue::Null, JsonValue::Number)
}

pub(crate) struct JsNumber(pub(crate) f64);

impl std::fmt::Display for JsNumber {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    let number = self.0;
    if number.is_nan() {
      return formatter.write_str("NaN");
    }
    if number == 0.0 {
      return formatter.write_str("0");
    }
    if number.is_infinite() {
      return formatter.write_str(if number > 0.0 {
        "Infinity"
      } else {
        "-Infinity"
      });
    }

    let magnitude = number.abs();
    if (1e-6..1e21).contains(&magnitude) {
      return write!(formatter, "{number}");
    }
    if magnitude < 1e-6 {
      return write!(formatter, "{number:e}");
    }

    let mut scientific = format!("{number:e}");
    if let Some(position) = scientific.find('e') {
      scientific.insert(position + 1, '+');
    }
    formatter.write_str(&scientific)
  }
}

#[must_use]
pub(crate) fn number_to_js_string(number: f64) -> String {
  JsNumber(number).to_string()
}

fn json_number_text(number: &serde_json::Number, missing: &str) -> String {
  if let Some(integer) = number.as_i64() {
    integer.to_string()
  } else if let Some(integer) = number.as_u64() {
    integer.to_string()
  } else {
    number
      .as_f64()
      .map_or_else(|| missing.to_owned(), number_to_js_string)
  }
}
#[must_use]
pub(crate) fn js_to_string(value: &JsonValue) -> String {
  match value {
    JsonValue::Null => "null".to_owned(),
    JsonValue::Bool(flag) => flag.to_string(),
    JsonValue::Number(number) => json_number_text(number, "NaN"),
    JsonValue::String(text) => text.clone(),
    JsonValue::Array(items) => join_with(
      ",",
      items.iter().map(|item| match item {
        JsonValue::Null => String::new(),
        other => js_to_string(other),
      }),
    ),
    JsonValue::Object(_) => "[object Object]".to_owned(),
  }
}

#[must_use]
pub(crate) fn array_index_key(key: &str) -> Option<u32> {
  if !matches!(key.as_bytes(), [b'0'] | [b'1'..=b'9', ..]) {
    return None;
  }
  key.parse::<u32>().ok().filter(|index| *index != u32::MAX)
}

fn key_rank(key: &str) -> u32 {
  array_index_key(key).unwrap_or(u32::MAX)
}

fn in_js_order(map: &JsonObject) -> bool {
  map.keys().is_sorted_by_key(|key| key_rank(key))
}

#[must_use]
pub(crate) fn js_order<K: AsRef<str>, V>(entries: impl IntoIterator<Item = (K, V)>) -> Vec<(K, V)> {
  let mut entries: Vec<_> = entries.into_iter().collect();
  entries.sort_by_cached_key(|(key, _)| key_rank(key.as_ref()));
  entries
}

#[must_use]
pub(crate) fn js_key_order<K: AsRef<str>>(keys: impl IntoIterator<Item = K>) -> Vec<K> {
  js_order(keys.into_iter().map(|key| (key, ())))
    .into_iter()
    .map(|(key, ())| key)
    .collect()
}

#[must_use]
pub(crate) fn js_ordered_object(map: JsonObject) -> JsonObject {
  if in_js_order(&map) {
    map
  } else {
    js_order(map).into_iter().collect()
  }
}

pub(crate) fn js_object_entries(map: &JsonObject) -> impl Iterator<Item = (&String, &JsonValue)> {
  let mut entries = map.iter();
  let sorted = if in_js_order(map) {
    Vec::new()
  } else {
    js_order(entries.by_ref())
  };
  entries.chain(sorted)
}

#[must_use]
pub(crate) fn json_stringify(value: &JsonValue) -> String {
  let mut out = String::new();
  write_json(value, None, 0, &mut out);
  out
}

#[must_use]
pub(crate) fn json_stringify_pretty(value: &JsonValue) -> String {
  json_stringify_indent(value, "  ")
}

#[must_use]
pub(crate) fn json_stringify_indent(value: &JsonValue, indent: &str) -> String {
  let mut out = String::new();
  write_json(value, Some(indent), 0, &mut out);
  out
}

fn write_json(value: &JsonValue, indent: Option<&str>, depth: usize, out: &mut String) {
  match value {
    JsonValue::Null => out.push_str("null"),
    JsonValue::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
    JsonValue::Number(number) => out.push_str(&json_number_text(number, "null")),
    JsonValue::String(_) => out.push_str(&value.to_string()),
    JsonValue::Array(items) => {
      write_members(out, ['[', ']'], indent, depth, items.iter(), |item, out| {
        write_json(item, indent, depth + 1, out);
      });
    }
    JsonValue::Object(map) => write_members(
      out,
      ['{', '}'],
      indent,
      depth,
      js_object_entries(map),
      |(key, item), out| {
        out.push_str(&JsonValue::String(key.clone()).to_string());
        out.push(':');
        if indent.is_some() {
          out.push(' ');
        }
        write_json(item, indent, depth + 1, out);
      },
    ),
  }
}

fn write_members<T>(
  out: &mut String,
  [open, close]: [char; 2],
  indent: Option<&str>,
  depth: usize,
  mut entries: impl Iterator<Item = T>,
  mut write: impl FnMut(T, &mut String),
) {
  out.push(open);
  if let Some(first) = entries.next() {
    newline_indent(indent, depth + 1, out);
    write(first, out);
    for entry in entries {
      out.push(',');
      newline_indent(indent, depth + 1, out);
      write(entry, out);
    }
    newline_indent(indent, depth, out);
  }
  out.push(close);
}

fn newline_indent(indent: Option<&str>, depth: usize, out: &mut String) {
  if let Some(indent) = indent {
    out.push('\n');
    for _ in 0..depth {
      out.push_str(indent);
    }
  }
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;

  #[test]
  fn prints_numbers_like_ecmascript() {
    let cases = [
      (0.000_003, "0.000003"),
      (1e21, "1e+21"),
      (1.5e-7, "1.5e-7"),
      (123_456_789_012_345_680_000.0, "123456789012345680000"),
      (1e-7, "1e-7"),
      (0.1 + 0.2, "0.30000000000000004"),
      (-2.5e-10, "-2.5e-10"),
      (255.0, "255"),
      (1e300, "1e+300"),
    ];
    for (number, expected) in cases {
      assert_eq!(number_to_js_string(number), expected);
    }
  }

  #[test]
  fn parses_floats_like_number_parse_float() {
    let cases = [
      (" 12px", 12.0),
      ("1e3x", 1000.0),
      (".5", 0.5),
      ("-.5e-1", -0.05),
      ("Infinityx", f64::INFINITY),
      ("1e", 1.0),
      ("5.", 5.0),
    ];
    for (text, expected) in cases {
      assert!(
        (js_parse_float(text) - expected).abs() < 1e-12 || js_parse_float(text).is_infinite(),
        "{text}"
      );
    }
    assert!(js_parse_float("+-1").is_nan());
    assert!(js_parse_float("abc").is_nan());
  }

  #[test]
  fn stringifies_like_json_stringify() {
    let value = json!({ "b": 1, "2": 2, "10": 3, "01": 4, "a": [1.5, 1e21, null] });
    assert_eq!(
            json_stringify_pretty(&value),
            "{\n  \"2\": 2,\n  \"10\": 3,\n  \"b\": 1,\n  \"01\": 4,\n  \"a\": [\n    1.5,\n    1e+21,\n    null\n  ]\n}"
        );
    assert_eq!(
      json_stringify(&json!({ "x": [], "y": {} })),
      r#"{"x":[],"y":{}}"#
    );
    assert_eq!(js_trim("\u{FEFF} a \u{2028}"), "a");
    assert_eq!(utf16_len("a🙈"), 3);
    assert_eq!(eukhe_chord::json::utf16_prefix("a🙈b", 2), "a");
  }
}
