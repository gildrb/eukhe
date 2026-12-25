use eukhe_types::pi_ai::{JsonObject, JsonValue};

use crate::utils::js::{js_number_value, js_ordered_object};
use crate::utils::validation::js_value::string_to_number;

/// Keyword literals: JSON's and Python's (`json-lexer.ts:85-92`).
const KEYWORDS: [(&str, JsonValue); 6] = [
  ("true", JsonValue::Bool(true)),
  ("false", JsonValue::Bool(false)),
  ("null", JsonValue::Null),
  ("True", JsonValue::Bool(true)),
  ("False", JsonValue::Bool(false)),
  ("None", JsonValue::Null),
];

/// JS-only atoms a bareword never stands for: a tool must not run with a
/// non-finite or undefined argument read as a string (`json-lexer.ts:98-104`).
const NON_RECOVERABLE_BAREWORDS: [&str; 5] =
  ["NaN", "Infinity", "-Infinity", "+Infinity", "undefined"];

/// Whether an unquoted value is read as a string at this position: only
/// inside a container, never as the whole document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Barewords {
  Recovered,
  Refused,
}

/// `text` in the relaxed dialect, or `None` when even the dialect rejects it.
pub(crate) fn parse(text: &str) -> Option<JsonValue> {
  let mut parser = Parser {
    text,
    bytes: text.as_bytes(),
    pos: 0,
  };
  parser.skip_insignificant();
  let value = parser.value(Barewords::Refused)?;
  parser.skip_insignificant();
  (parser.pos == parser.bytes.len()).then_some(value)
}

/// The index of the first byte at or after `index` that is not whitespace or
/// part of a `//` or `/* */` comment. An unterminated block comment runs to
/// the end; a lone `/` stays.
fn skip_insignificant(bytes: &[u8], mut index: usize) -> usize {
  loop {
    while let Some(b' ' | b'\t' | b'\n' | b'\r') = bytes.get(index) {
      index += 1;
    }
    if bytes.get(index) != Some(&b'/') {
      return index;
    }
    if bytes.get(index + 1) == Some(&b'/') {
      // A line comment runs to its newline.
      index += 2;
      index += bytes[index..]
        .iter()
        .position(|&byte| byte == b'\n')
        .unwrap_or(bytes.len() - index);
    } else if bytes.get(index + 1) == Some(&b'*') {
      // A block comment runs to its closing `*/`; an unterminated
      // one runs to the end of the input.
      index += 2;
      let rest = &bytes[index..];
      index += rest
        .windows(2)
        .position(|pair| pair == b"*/".as_slice())
        .map_or(rest.len(), |close| close + 2);
    } else {
      return index;
    }
  }
}

struct Parser<'a> {
  text: &'a str,
  bytes: &'a [u8],
  pos: usize,
}

impl Parser<'_> {
  fn skip_insignificant(&mut self) {
    self.pos = skip_insignificant(self.bytes, self.pos);
  }

  fn value(&mut self, barewords: Barewords) -> Option<JsonValue> {
    let byte = *self.bytes.get(self.pos)?;
    if byte == b'{' {
      self.object()
    } else if byte == b'[' {
      self.array()
    } else if matches!(byte, b'"' | b'\'') {
      self.string(byte).map(JsonValue::String)
    } else if matches!(byte, b'-' | b'+' | b'.' | b'0'..=b'9') {
      self.number()
    } else {
      self.keyword().or_else(|| {
        (barewords == Barewords::Recovered)
          .then(|| self.bareword().map(JsonValue::String))
          .flatten()
      })
    }
  }

  /// A string opened by `quote` at the cursor (`json-lexer.ts:228-357`). A
  /// double quote closes at the first unescaped `"`, as in JSON; a single
  /// quote closes only before a value terminator.
  fn string(&mut self, quote: u8) -> Option<String> {
    let mut out = String::new();
    let mut index = self.pos + 1;
    let mut run_start = index;
    while let Some(&byte) = self.bytes.get(index) {
      if byte == quote {
        if quote == b'"' || self.quote_closes(index + 1) {
          out.push_str(&self.text[run_start..index]);
          self.pos = index + 1;
          return Some(out);
        }
        index += 1;
        continue;
      }
      if byte != b'\\' {
        index += 1;
        continue;
      }
      out.push_str(&self.text[run_start..index]);
      // A backslash at the end leaves the string unterminated.
      let escape = *self.bytes.get(index + 1)?;
      index += 2;
      if escape == b'\'' {
        out.push('\'');
      } else if escape == b'u' {
        if let Ok((character, end)) = super::unicode_escape(self.bytes, index) {
          index = end;
          out.push(character);
        } else {
          // An invalid `\u` stays literal.
          out.push_str("\\u");
        }
      } else if let Some(character) = super::simple_escape(escape) {
        out.push(character);
      } else {
        // Keep the backslash; the escaped character (possibly
        // multi-byte) starts the next run.
        out.push('\\');
        index -= 1;
      }
      run_start = index;
    }
    None
  }

  /// Whether a single quote closes its string: the next significant byte
  /// ends a value, or the input ends (`json-lexer.ts:364-372`).
  fn quote_closes(&self, from: usize) -> bool {
    matches!(
      self.bytes.get(skip_insignificant(self.bytes, from)),
      Some(b',' | b'}' | b']' | b':') | None
    )
  }

  /// A numeric token read with JS `Number(token)`; a non-finite or
  /// malformed token is rejected (`json-lexer.ts:380-391`).
  fn number(&mut self) -> Option<JsonValue> {
    let start = self.pos;
    self.pos += self.bytes[start..]
      .iter()
      .take_while(|&&byte| byte.is_ascii_hexdigit() || b"+-.xX".contains(&byte))
      .count();
    let number = string_to_number(&self.text[start..self.pos]);
    number.is_finite().then(|| js_number_value(number))
  }

  /// A keyword at the cursor that no identifier character continues
  /// (`Truex` is no keyword).
  fn keyword(&mut self) -> Option<JsonValue> {
    let rest = &self.bytes[self.pos..];
    let (word, value) = KEYWORDS.iter().find(|(word, _)| {
      rest.starts_with(word.as_bytes())
        && !rest
          .get(word.len())
          .is_some_and(|&byte| byte.is_ascii_alphanumeric() || b"_$".contains(&byte))
    })?;
    self.pos += word.len();
    Some(value.clone())
  }

  /// An unquoted value up to `,`, `}`, `]`, or a line end, trailing
  /// whitespace trimmed (`json-lexer.ts:437-461`).
  fn bareword(&mut self) -> Option<String> {
    let start = self.pos;
    let mut index = start;
    loop {
      // The end of the input first: a truncated value.
      let byte = *self.bytes.get(index)?;
      if matches!(byte, b',' | b'}' | b']' | b'\n' | b'\r') {
        break;
      }
      if matches!(byte, b'"' | b'{' | b'[') {
        return None;
      }
      // A `:` before `/` or `\` is a URL or a Windows path.
      if byte == b':' && !matches!(self.bytes.get(index + 1), Some(b'/' | b'\\')) {
        return None;
      }
      index += 1;
    }
    let word = self.text[start..index].trim_end_matches([' ', '\t']);
    if NON_RECOVERABLE_BAREWORDS.contains(&word) {
      return None;
    }
    self.pos = index;
    Some(word.to_owned())
  }

  /// An unquoted key: up to `:`, `,`, `}`, or whitespace; never empty.
  fn unquoted_key(&mut self) -> Option<String> {
    let start = self.pos;
    self.pos += self.bytes[start..]
      .iter()
      .take_while(|&&byte| !b":,} \t\n\r".contains(&byte))
      .count();
    (self.pos > start).then(|| self.text[start..self.pos].to_owned())
  }

  fn delimited(
    &mut self,
    close: u8,
    mut parse_item: impl FnMut(&mut Self) -> Option<()>,
  ) -> Option<()> {
    self.pos += 1;
    loop {
      self.skip_insignificant();
      // Leading, repeated and trailing commas all denote an absent item.
      let next = *self.bytes.get(self.pos)?;
      if next != close && next != b',' {
        parse_item(self)?;
        self.skip_insignificant();
      }
      let separator = *self.bytes.get(self.pos)?;
      if separator == close {
        self.pos += 1;
        return Some(());
      }
      if separator != b',' {
        return None;
      }
      self.pos += 1;
    }
  }

  fn object(&mut self) -> Option<JsonValue> {
    let mut map = JsonObject::new();
    self.delimited(b'}', |parser| {
      let key = if let quote @ (b'"' | b'\'') = *parser.bytes.get(parser.pos)? {
        parser.string(quote)?
      } else {
        parser.unquoted_key()?
      };
      parser.skip_insignificant();
      if parser.bytes.get(parser.pos) != Some(&b':') {
        return None;
      }
      parser.pos += 1;
      parser.skip_insignificant();
      let value = parser.value(Barewords::Recovered)?;
      map.insert(key, value);
      Some(())
    })?;
    Some(JsonValue::Object(js_ordered_object(map)))
  }

  fn array(&mut self) -> Option<JsonValue> {
    let mut items = Vec::new();
    self.delimited(b']', |parser| {
      items.push(parser.value(Barewords::Recovered)?);
      Some(())
    })?;
    Some(JsonValue::Array(items))
  }
}

#[cfg(test)]
#[path = "relaxed_tests.rs"]
mod tests;
