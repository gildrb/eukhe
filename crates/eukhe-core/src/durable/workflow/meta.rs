use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};

/// What a script's `meta` declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkflowMeta {
  pub(crate) name: String,
  pub(crate) description: String,
  /// Phase titles, in order.
  pub(crate) phases: Vec<String>,
}

/// A script split into its meta and the body the VM runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedScript {
  pub(crate) meta: WorkflowMeta,
  /// The script with `export const meta = <literal>;` replaced by
  /// `const meta = <JSON>;`.
  pub(crate) body: String,
}

const META_PREFIX: &str = "export const meta";

/// Why a script's `meta` cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum WorkflowMetaError {
  /// The script does not start with `export const meta`.
  #[error("a workflow script starts with `export const meta = {{ name, description, phases }}`")]
  MissingMeta,
  /// `export const meta` is not followed by `=`.
  #[error("`export const meta` must be assigned a literal")]
  NotAssigned,
  /// The literal is not pure; `shown` is the text where reading stopped.
  #[error("meta must be a pure literal: {problem} at `{shown}`")]
  NotPure {
    #[source]
    problem: LiteralProblem,
    shown: String,
  },
  /// The literal is not an object.
  #[error("meta must be an object")]
  NotObject,
  /// `name` or `description` is missing, blank, or not a string.
  #[error("meta.{key} must be a non-empty string")]
  NotNonEmptyString { key: &'static str },
  /// `phases` is missing or not an array.
  #[error("meta.phases must be an array")]
  PhasesNotArray,
  /// A `phases` object lacks a string `title`.
  #[error("each meta.phases item needs a string title")]
  PhaseWithoutTitle,
  /// A `phases` item is neither an object nor a string.
  #[error("each meta.phases item is {{ title }} or a string")]
  PhaseNotTitleOrString,
}

/// What makes a `meta` literal impure.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum LiteralProblem {
  #[error("an identifier or call is not a literal")]
  NotALiteral,
  #[error("the literal ends early")]
  EndsEarly,
  #[error("expected a key")]
  ExpectedKey,
  #[error("expected `:`")]
  ExpectedColon,
  #[error("expected `,` or `}}`")]
  ExpectedCommaOrBrace,
  #[error("expected `,` or `]`")]
  ExpectedCommaOrBracket,
  #[error("unterminated string")]
  UnterminatedString,
  #[error("a template substitution is not a literal")]
  TemplateSubstitution,
  /// Fewer than four characters follow `\u`.
  #[error("bad \\u")]
  ShortUnicodeEscape,
  /// The four characters after `\u` are not hex.
  #[error("bad \\u escape")]
  UnicodeEscapeHex(#[source] std::num::ParseIntError),
  /// The `\u` code is not a Unicode scalar value.
  #[error("bad \\u escape")]
  UnicodeEscapeScalar { code: u32 },
  /// The number does not parse.
  #[error("bad number")]
  Number(#[source] std::num::ParseFloatError),
  /// The number is not finite.
  #[error("bad number")]
  NonFiniteNumber,
}

/// Split `script` into its meta and body.
///
/// # Errors
///
/// The script does not start with `export const meta = { ... }` (comments
/// and blank lines may come first), the literal is not pure, or it lacks a
/// string `name`, a string `description`, or a `phases` array of
/// `{ title }` objects or strings.
pub(crate) fn parse_script(script: &str) -> Result<ParsedScript, WorkflowMetaError> {
  let start = skip_trivia(script, 0);
  if !script[start..].starts_with(META_PREFIX) {
    return Err(WorkflowMetaError::MissingMeta);
  }
  let mut parser = Parser {
    text: script,
    at: start + META_PREFIX.len(),
  };
  parser.trivia();
  if !parser.eat('=') {
    return Err(WorkflowMetaError::NotAssigned);
  }
  let value = parser.value()?;
  let after = skip_trivia(script, parser.at);
  let end = after + usize::from(script[after..].starts_with(';'));
  let meta = meta_of(&value)?;
  let body = format!("const meta = {value};{}", &script[end..]);
  Ok(ParsedScript { meta, body })
}

fn meta_of(value: &Value) -> Result<WorkflowMeta, WorkflowMetaError> {
  let Value::Object(object) = value else {
    return Err(WorkflowMetaError::NotObject);
  };
  let text = |key: &'static str| {
    object
      .get(key)
      .and_then(super::non_blank)
      .ok_or(WorkflowMetaError::NotNonEmptyString { key })
  };
  let name = text("name")?;
  let description = text("description")?;
  let Some(Value::Array(items)) = object.get("phases") else {
    return Err(WorkflowMetaError::PhasesNotArray);
  };
  let phases = items
    .iter()
    .map(|item| match item {
      Value::String(title) => Ok(title.clone()),
      Value::Object(phase) => phase
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or(WorkflowMetaError::PhaseWithoutTitle),
      Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) => {
        Err(WorkflowMetaError::PhaseNotTitleOrString)
      }
    })
    .collect::<Result<Vec<String>, WorkflowMetaError>>()?;
  Ok(WorkflowMeta {
    name,
    description,
    phases,
  })
}

/// The index after the whitespace and comments from `at`.
fn skip_trivia(text: &str, at: usize) -> usize {
  let mut parser = Parser { text, at };
  parser.trivia();
  parser.at
}

struct Parser<'a> {
  text: &'a str,
  at: usize,
}

impl Parser<'_> {
  fn rest(&self) -> &str {
    &self.text[self.at..]
  }

  fn peek(&self) -> Option<char> {
    self.rest().chars().next()
  }

  fn eat(&mut self, expected: char) -> bool {
    let matched = self.peek() == Some(expected);
    self.at += usize::from(matched) * expected.len_utf8();
    matched
  }

  fn trivia(&mut self) {
    loop {
      let rest = self.rest();
      let trimmed = rest.trim_start();
      let skipped = rest.len() - trimmed.len();
      let comment = trimmed
        .strip_prefix("//")
        .map(|comment| 2 + comment.find('\n').unwrap_or(comment.len()))
        .or_else(|| {
          trimmed
            .strip_prefix("/*")
            .map(|comment| 2 + comment.find("*/").map_or(comment.len(), |end| end + 2))
        });
      self.at += skipped;
      let Some(length) = comment else { return };
      self.at += length;
    }
  }

  fn error(&self, problem: LiteralProblem) -> WorkflowMetaError {
    WorkflowMetaError::NotPure {
      problem,
      shown: self.rest().chars().take(24).collect(),
    }
  }

  fn value(&mut self) -> Result<Value, WorkflowMetaError> {
    self.trivia();
    let Some(c) = self.peek() else {
      return Err(self.error(LiteralProblem::EndsEarly));
    };
    if c == '{' {
      return self.object();
    }
    if c == '[' {
      return self.array();
    }
    if matches!(c, '"' | '\'' | '`') {
      return self.string(c).map(Value::String);
    }
    if c == '-' || c.is_ascii_digit() {
      return self.number();
    }
    match self.word().as_str() {
      "true" => Ok(Value::Bool(true)),
      "false" => Ok(Value::Bool(false)),
      "null" => Ok(Value::Null),
      _ => Err(self.error(LiteralProblem::NotALiteral)),
    }
  }

  fn word(&mut self) -> String {
    let length = self
      .rest()
      .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
      .unwrap_or_else(|| self.rest().len());
    let word = self.rest()[..length].to_owned();
    self.at += length;
    word
  }

  fn object(&mut self) -> Result<Value, WorkflowMetaError> {
    self.eat('{');
    let mut object = Map::new();
    self.sequence('}', LiteralProblem::ExpectedCommaOrBrace, |parser| {
      let key = if let Some(quote @ ('"' | '\'')) = parser.peek() {
        parser.string(quote)?
      } else if matches!(parser.peek(), Some(c) if c.is_alphabetic() || c == '_' || c == '$') {
        parser.word()
      } else {
        return Err(parser.error(LiteralProblem::ExpectedKey));
      };
      parser.trivia();
      if !parser.eat(':') {
        return Err(parser.error(LiteralProblem::ExpectedColon));
      }
      object.insert(key, parser.value()?);
      Ok(())
    })?;
    Ok(Value::Object(object))
  }

  fn array(&mut self) -> Result<Value, WorkflowMetaError> {
    self.eat('[');
    let mut items = Vec::new();
    self.sequence(']', LiteralProblem::ExpectedCommaOrBracket, |parser| {
      items.push(parser.value()?);
      Ok(())
    })?;
    Ok(Value::Array(items))
  }

  /// Comma-separated members with an optional trailing comma.
  fn sequence(
    &mut self,
    close: char,
    missing_separator: LiteralProblem,
    mut member: impl FnMut(&mut Self) -> Result<(), WorkflowMetaError>,
  ) -> Result<(), WorkflowMetaError> {
    self.trivia();
    while !self.eat(close) {
      member(self)?;
      self.trivia();
      if !self.eat(',') && self.peek() != Some(close) {
        return Err(self.error(missing_separator));
      }
      self.trivia();
    }
    Ok(())
  }

  fn string(&mut self, quote: char) -> Result<String, WorkflowMetaError> {
    self.eat(quote);
    let mut out = String::new();
    loop {
      let Some(c) = self.peek() else {
        return Err(self.error(LiteralProblem::UnterminatedString));
      };
      self.at += c.len_utf8();
      if c == quote {
        return Ok(out);
      }
      if quote == '`' && c == '$' && self.peek() == Some('{') {
        return Err(self.error(LiteralProblem::TemplateSubstitution));
      }
      if c != '\\' {
        out.push(c);
        continue;
      }
      let Some(escaped) = self.peek() else {
        return Err(self.error(LiteralProblem::UnterminatedString));
      };
      self.at += escaped.len_utf8();
      out.push(if escaped == 'u' {
        let Some(hex) = self.rest().get(..4) else {
          return Err(self.error(LiteralProblem::ShortUnicodeEscape));
        };
        let code = u32::from_str_radix(hex, 16)
          .map_err(|error| self.error(LiteralProblem::UnicodeEscapeHex(error)))?;
        self.at += 4;
        let Some(character) = char::from_u32(code) else {
          return Err(self.error(LiteralProblem::UnicodeEscapeScalar { code }));
        };
        character
      } else {
        const ESCAPES: &[(char, char)] = &[
          ('n', '\n'),
          ('t', '\t'),
          ('r', '\r'),
          ('b', '\u{8}'),
          ('f', '\u{c}'),
          ('0', '\0'),
        ];
        ESCAPES
          .iter()
          .find(|(from, _)| *from == escaped)
          .map_or(escaped, |(_, to)| *to)
      });
    }
  }

  fn number(&mut self) -> Result<Value, WorkflowMetaError> {
    let length = self
      .rest()
      .find(|c: char| !(c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E')))
      .unwrap_or_else(|| self.rest().len());
    let text = &self.rest()[..length];
    let value = text.parse::<i64>().map_or_else(
      |_| {
        text
          .parse::<f64>()
          .map_err(|error| self.error(LiteralProblem::Number(error)))
          .and_then(|float| {
            Number::from_f64(float)
              .map(Value::Number)
              .ok_or_else(|| self.error(LiteralProblem::NonFiniteNumber))
          })
      },
      |integer| Ok(Value::Number(integer.into())),
    )?;
    self.at += length;
    Ok(value)
  }
}

#[cfg(test)]
#[path = "meta_tests.rs"]
mod tests;
