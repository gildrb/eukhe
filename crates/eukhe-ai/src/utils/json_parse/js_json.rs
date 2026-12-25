use eukhe_types::pi_ai::{JsonObject, JsonValue};

use crate::utils::js::{js_number_value, js_ordered_object, utf16_len};

/// A `SyntaxError` from `JSON.parse`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct JsonSyntaxError {
  pub message: String,
}

/// JS `JSON.parse(text)`.
pub(crate) fn parse(text: &str) -> Result<JsonValue, JsonSyntaxError> {
  let mut parser = Parser {
    text,
    bytes: text.as_bytes(),
    pos: 0,
  };
  parser.skip_whitespace();
  let value = parser.parse_value()?;
  parser.skip_whitespace();
  if parser.pos < parser.bytes.len() {
    return Err(parser.located("Unexpected non-whitespace character after JSON"));
  }
  Ok(value)
}

/// Context characters V8 shows on each side of an unexpected token.
const MAX_CONTEXT_CHARACTERS: usize = 10;

/// Source length (UTF-16) from which V8 shows a context window instead of the
/// whole source.
const MIN_ORIGINAL_SOURCE_LENGTH_FOR_CONTEXT: usize = 21;

/// Sources V8 reports as a whole (`"undefined" is not valid JSON`): what
/// `JSON.parse` receives for common non-string arguments.
const SPECIAL_SOURCES: [&str; 4] = ["undefined", "NaN", "Infinity", "[object Object]"];

struct Parser<'a> {
  text: &'a str,
  bytes: &'a [u8],
  pos: usize,
}

impl Parser<'_> {
  fn position(&self) -> usize {
    utf16_len(&self.text[..self.pos.min(self.text.len())])
  }

  /// V8's `(line L column C)`: `\n`, `\r`, and `\r\n` each end a line; the
  /// column counts UTF-16 code units from the line start, 1-based.
  fn line_column(&self) -> (usize, usize) {
    let end = self.pos.min(self.bytes.len());
    let mut line = 1;
    let mut line_start = 0;
    let mut index = 0;
    while index < end {
      if self.bytes[index] == b'\r' && index + 1 < end && self.bytes[index + 1] == b'\n' {
        index += 1;
      }
      if let b'\r' | b'\n' = self.bytes[index] {
        line += 1;
        line_start = index + 1;
      }
      index += 1;
    }
    (line, 1 + utf16_len(&self.text[line_start..end]))
  }

  /// A V8 `<message> in JSON at position ...` error.
  fn error_at(&self, message: &str) -> JsonSyntaxError {
    self.located(&format!("{message} in JSON"))
  }

  /// `<lead> at position P (line L column C)`.
  fn located(&self, lead: &str) -> JsonSyntaxError {
    let (line, column) = self.line_column();
    JsonSyntaxError {
      message: format!(
        "{lead} at position {} (line {line} column {column})",
        self.position()
      ),
    }
  }

  /// V8's unexpected-token message for the character at the cursor, or the
  /// end-of-input message at the end of the source.
  fn unexpected(&self) -> JsonSyntaxError {
    if self.pos >= self.bytes.len() {
      return JsonSyntaxError {
        message: "Unexpected end of JSON input".to_owned(),
      };
    }
    if SPECIAL_SOURCES.contains(&self.text) {
      return JsonSyntaxError {
        message: format!("\"{}\" is not valid JSON", self.text),
      };
    }
    let units: Vec<u16> = self.text.encode_utf16().collect();
    let pos = self.position();
    let token = String::from_utf16_lossy(&units[pos..=pos]);
    let len = units.len();
    let message = if len < MIN_ORIGINAL_SOURCE_LENGTH_FOR_CONTEXT {
      format!(
        "Unexpected token '{token}', \"{}\" is not valid JSON",
        self.text
      )
    } else {
      let start = pos.saturating_sub(MAX_CONTEXT_CHARACTERS);
      let end = (pos + MAX_CONTEXT_CHARACTERS).min(len);
      let snippet = String::from_utf16_lossy(&units[start..end]);
      let prefix = if pos < MAX_CONTEXT_CHARACTERS {
        "\""
      } else {
        "...\""
      };
      let suffix = if end == len { "\"" } else { "\"..." };
      format!("Unexpected token '{token}', {prefix}{snippet}{suffix} is not valid JSON")
    };
    JsonSyntaxError { message }
  }

  fn skip_whitespace(&mut self) {
    while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.bytes.get(self.pos) {
      self.pos += 1;
    }
  }

  fn parse_value(&mut self) -> Result<JsonValue, JsonSyntaxError> {
    type ValueParseFn = for<'a> fn(&mut Parser<'a>) -> Result<JsonValue, JsonSyntaxError>;
    const VALUE_PARSERS: &[(u8, ValueParseFn)] = &[
      (b'{', |parser| parser.parse_object()),
      (b'[', |parser| parser.parse_array()),
      (b'"', |parser| parser.parse_string().map(JsonValue::String)),
      (b't', |parser| {
        parser.parse_literal("true", JsonValue::Bool(true))
      }),
      (b'f', |parser| {
        parser.parse_literal("false", JsonValue::Bool(false))
      }),
      (b'n', |parser| parser.parse_literal("null", JsonValue::Null)),
      (b'-', |parser| parser.parse_number()),
    ];
    let byte = self.bytes.get(self.pos).copied();
    if byte.is_some_and(|byte| byte.is_ascii_digit()) {
      return self.parse_number();
    }
    let Some(parse) = byte.and_then(|byte| {
      VALUE_PARSERS
        .iter()
        .find_map(|(expected, parse)| (*expected == byte).then_some(*parse))
    }) else {
      return Err(self.unexpected());
    };
    parse(self)
  }

  fn parse_literal(
    &mut self,
    literal: &str,
    value: JsonValue,
  ) -> Result<JsonValue, JsonSyntaxError> {
    for expected in literal.bytes() {
      if self.bytes.get(self.pos) != Some(&expected) {
        return Err(self.unexpected());
      }
      self.pos += 1;
    }
    Ok(value)
  }

  fn parse_number(&mut self) -> Result<JsonValue, JsonSyntaxError> {
    let start = self.pos;
    if self.bytes.get(self.pos) == Some(&b'-') {
      self.pos += 1;
    }
    if self.bytes.get(self.pos) == Some(&b'0') {
      self.pos += 1;
      if self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
        return Err(self.error_at("Unexpected number"));
      }
    } else if matches!(self.bytes.get(self.pos), Some(b'1'..=b'9')) {
      self.skip_digits();
    } else {
      return Err(self.error_at("No number after minus sign"));
    }
    if self.bytes.get(self.pos) == Some(&b'.') {
      self.pos += 1;
      if !self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
        return Err(self.error_at("Unterminated fractional number"));
      }
      self.skip_digits();
    }
    if let Some(b'e' | b'E') = self.bytes.get(self.pos) {
      self.pos += 1;
      if let Some(b'+' | b'-') = self.bytes.get(self.pos) {
        self.pos += 1;
      }
      if !self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
        return Err(self.error_at("Exponent part is missing a number"));
      }
      self.skip_digits();
    }
    let literal = &self.text[start..self.pos];
    let number: f64 = literal
      .parse()
      .map_err(|_| self.error_at(&format!("Unexpected number '{literal}'")))?;
    Ok(js_number_value(number))
  }

  fn skip_digits(&mut self) {
    while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
      self.pos += 1;
    }
  }

  fn parse_string(&mut self) -> Result<String, JsonSyntaxError> {
    self.pos += 1;
    let mut out = String::new();
    let mut run_start = self.pos;
    loop {
      let Some(&byte) = self.bytes.get(self.pos) else {
        return Err(self.error_at("Unterminated string"));
      };
      if byte == b'"' {
        out.push_str(&self.text[run_start..self.pos]);
        self.pos += 1;
        return Ok(out);
      } else if byte == b'\\' {
        out.push_str(&self.text[run_start..self.pos]);
        self.parse_escape(&mut out)?;
        run_start = self.pos;
      } else if byte <= 0x1F {
        return Err(self.error_at("Bad control character in string literal"));
      } else {
        self.pos += 1;
      }
    }
  }

  fn parse_escape(&mut self, out: &mut String) -> Result<(), JsonSyntaxError> {
    self.pos += 1;
    let Some(&escape) = self.bytes.get(self.pos) else {
      return Err(self.unexpected());
    };
    if let Some(c) = super::simple_escape(escape) {
      out.push(c);
      self.pos += 1;
      return Ok(());
    }
    if escape != b'u' {
      return Err(self.error_at("Bad escaped character"));
    }
    self.pos += 1;
    let (character, end) = super::unicode_escape(self.bytes, self.pos).map_err(|index| {
      self.pos = index;
      self.error_at("Bad Unicode escape")
    })?;
    self.pos = end;
    out.push(character);
    Ok(())
  }

  fn parse_delimited(
    &mut self,
    close: u8,
    separator_error: &str,
    mut parse_item: impl FnMut(&mut Self) -> Result<(), JsonSyntaxError>,
  ) -> Result<(), JsonSyntaxError> {
    self.pos += 1;
    self.skip_whitespace();
    if self.bytes.get(self.pos) == Some(&close) {
      self.pos += 1;
      return Ok(());
    }
    loop {
      parse_item(self)?;
      self.skip_whitespace();
      if self.bytes.get(self.pos) == Some(&b',') {
        self.pos += 1;
        self.skip_whitespace();
      } else if self.bytes.get(self.pos) == Some(&close) {
        self.pos += 1;
        return Ok(());
      } else {
        return Err(self.error_at(separator_error));
      }
    }
  }

  fn parse_array(&mut self) -> Result<JsonValue, JsonSyntaxError> {
    let mut items = Vec::new();
    self.parse_delimited(b']', "Expected ',' or ']' after array element", |parser| {
      items.push(parser.parse_value()?);
      Ok(())
    })?;
    Ok(JsonValue::Array(items))
  }

  fn parse_object(&mut self) -> Result<JsonValue, JsonSyntaxError> {
    let mut map = JsonObject::new();
    self.parse_delimited(b'}', "Expected ',' or '}' after property value", |parser| {
      if parser.bytes.get(parser.pos) != Some(&b'"') {
        return Err(parser.error_at(if map.is_empty() {
          "Expected property name or '}'"
        } else {
          "Expected double-quoted property name"
        }));
      }
      let key = parser.parse_string()?;
      parser.skip_whitespace();
      if parser.bytes.get(parser.pos) != Some(&b':') {
        return Err(parser.error_at("Expected ':' after property name"));
      }
      parser.pos += 1;
      parser.skip_whitespace();
      let value = parser.parse_value()?;
      map.insert(key, value);
      Ok(())
    })?;
    Ok(JsonValue::Object(js_ordered_object(map)))
  }
}

#[cfg(test)]
#[path = "js_json_tests.rs"]
mod tests;
