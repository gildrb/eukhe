use eukhe_ai::utils::json_parse::{parse_json_with_repair, JsonSyntaxError};
use eukhe_types::pi_ai::{JsonObject, JsonValue};

/// The open tag of a Hermes or Qwen3 call section.
const TOOL_CALL_OPEN: &str = "<tool_call>";
/// The close tag of a Hermes or Qwen3 call section.
const TOOL_CALL_CLOSE: &str = "</tool_call>";
/// The open tag of one Qwen3-Coder XML call.
const FUNCTION_OPEN: &str = "<function=";
/// The close tag of one Qwen3-Coder XML call.
const FUNCTION_CLOSE: &str = "</function>";
/// The open tag of one Qwen3-Coder XML argument.
const PARAMETER_OPEN: &str = "<parameter=";
/// The close tag of one Qwen3-Coder XML argument.
const PARAMETER_CLOSE: &str = "</parameter>";
/// The open tag of an omp "qwen" call section.
const TOOL_CALLS_OPEN: &str = "<tool_calls>";
/// The close tag of an omp "qwen" call section.
const TOOL_CALLS_CLOSE: &str = "</tool_calls>";
/// The token that opens a Kimi call section.
const KIMI_SECTION_BEGIN: &str = "<|tool_calls_section_begin|>";
/// The token that closes a Kimi call section.
const KIMI_SECTION_END: &str = "<|tool_calls_section_end|>";
/// The token that opens one Kimi call.
const KIMI_CALL_BEGIN: &str = "<|tool_call_begin|>";
/// The token that closes one Kimi call.
const KIMI_CALL_END: &str = "<|tool_call_end|>";
/// The token between the Kimi call id and its JSON arguments.
const KIMI_ARGUMENT_BEGIN: &str = "<|tool_call_argument_begin|>";
/// The two spellings of the DSML pipe: fullwidth (U+FF5C) and ASCII.
const DSML_PIPES: [char; 2] = ['｜', '|'];

/// The markup family a leaked call was written in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Markup {
  /// Hermes, Qwen2.5 and Qwen3 JSON:
  /// `<tool_call>{"name": "x", "arguments": {...}}</tool_call>`.
  Hermes,
  /// Qwen3-Coder XML: `<tool_call><function=x><parameter=k>v</parameter>
  /// </function></tool_call>`.
  Qwen3,
  /// The omp "qwen" pattern: self-closing elements in a section,
  /// `<tool_calls><x k="v"/></tool_calls>`.
  QwenXml,
  /// Kimi section tokens: `<|tool_calls_section_begin|>` and
  /// `<|tool_call_begin|>functions.x:0<|tool_call_argument_begin|>{...}`.
  Kimi,
  /// `DeepSeek` DSML: `<｜DSML｜tool_calls><｜DSML｜invoke name="x">...`,
  /// with fullwidth or ASCII pipes.
  Dsml,
}

/// Why leaked tool-call markup does not parse: a short reason.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum LeakParseError {
  #[error("the <tool_call> section has no close tag")]
  ToolCallUnclosed,
  #[error("the tool call is not valid JSON: {source}")]
  ToolCallNotJson {
    #[source]
    source: JsonSyntaxError,
  },
  #[error("the tool call is not a JSON object")]
  ToolCallNotAnObject,
  #[error("the tool call has no name")]
  ToolCallNoName,
  #[error("the tool call arguments are not a JSON object")]
  ArgumentsNotAnObject,
  #[error("the tool call arguments are not valid JSON: {source}")]
  ArgumentsNotJson {
    #[source]
    source: JsonSyntaxError,
  },
  #[error("the <function=> tag has no end")]
  FunctionTagUnended,
  #[error("the <function=> tag has no name")]
  FunctionTagNoName,
  #[error("the function {name} has no close tag")]
  FunctionUnclosed { name: String },
  #[error("the <parameter=> tag has no end")]
  ParameterTagUnended,
  #[error("the <parameter=> tag has no name")]
  ParameterTagNoName,
  #[error("the parameter {key} has no close tag")]
  ParameterUnclosed { key: String },
  #[error("the <tool_calls> section has no close tag")]
  ToolCallsUnclosed,
  #[error("a <tool_calls> element has no tool name")]
  ElementNoName,
  #[error("the {name} element has a bad attribute")]
  BadAttribute { name: String },
  #[error("the Kimi tool-call section has no end token")]
  KimiSectionUnended,
  #[error("a Kimi tool call has no argument token")]
  KimiNoArgumentToken,
  #[error("a Kimi tool call has no name")]
  KimiNoName,
  #[error("the Kimi tool call {name} has no end token")]
  KimiCallUnended { name: String },
  #[error("the DSML tool_calls section has no close tag")]
  DsmlSectionUnclosed,
  #[error("a DSML invoke tag has no end")]
  DsmlInvokeTagUnended,
  #[error("a DSML invoke has no name")]
  DsmlInvokeNoName,
  #[error("the DSML invoke {name} has no close tag")]
  DsmlInvokeUnclosed { name: String },
  #[error("a DSML parameter tag has no end")]
  DsmlParameterTagUnended,
  #[error("a parameter of {name} has no name")]
  DsmlParameterNoName { name: String },
  #[error("the tool-call section has no call")]
  NoCall,
  /// Every call parsed, but one names a tool the request did not offer.
  #[error("it names no offered tool {name:?}")]
  UnknownTool { name: String },
}

impl Markup {
  /// The name of the family: `hermes`, `qwen3`, `qwen-xml`, `kimi` or
  /// `dsml`.
  pub(crate) fn as_str(self) -> &'static str {
    ["hermes", "qwen3", "qwen-xml", "kimi", "dsml"][self as usize]
  }

  /// Reads one call section of this family. `body` starts after the open
  /// tag of the section. The calls of the section go to `calls` in text
  /// order. Returns the length of `body` up to the end of the close tag, or
  /// the reason the section does not parse.
  #[allow(clippy::too_many_lines)] // One arm per family, as omp has one scanner per dialect.
  fn section(self, body: &str, calls: &mut Vec<LeakedCall>) -> Result<usize, LeakParseError> {
    match self {
      // omp dialect/hermes.ts:147-159 (`#parseCall`).
      Self::Hermes => {
        let Some(close) = body.find(TOOL_CALL_CLOSE) else {
          return Err(::core::convert::Into::into(
            LeakParseError::ToolCallUnclosed,
          ));
        };
        let JsonValue::Object(mut call) = parse_json_with_repair(body[..close].trim())
          .map_err(|source| LeakParseError::ToolCallNotJson { source })?
        else {
          return Err(LeakParseError::ToolCallNotAnObject);
        };
        let Some(JsonValue::String(name)) = call.remove("name") else {
          return Err(LeakParseError::ToolCallNoName);
        };
        if name.is_empty() {
          return Err(LeakParseError::ToolCallNoName);
        }
        let arguments = match call
          .remove("arguments")
          .or_else(|| call.remove("parameters"))
        {
          None => JsonObject::new(),
          Some(JsonValue::Object(arguments)) => arguments,
          Some(JsonValue::String(arguments)) => parse_object(&arguments)?,
          Some(
            JsonValue::Null | JsonValue::Bool(_) | JsonValue::Number(_) | JsonValue::Array(_),
          ) => return Err(LeakParseError::ArgumentsNotAnObject),
        };
        calls.push(LeakedCall { name, arguments });
        Ok(close + TOOL_CALL_CLOSE.len())
      }
      // The Qwen3-Coder XML call format (the `qwen3coder` parser of vLLM).
      Self::Qwen3 => {
        let Some(close) = body.find(TOOL_CALL_CLOSE) else {
          return Err(::core::convert::Into::into(
            LeakParseError::ToolCallUnclosed,
          ));
        };
        let mut rest = body[..close].trim_start();
        while let Some(function) = rest.strip_prefix(FUNCTION_OPEN) {
          let (name, mut parameters, function_after) = named_tag(
            function,
            FUNCTION_CLOSE,
            LeakParseError::FunctionTagUnended,
            LeakParseError::FunctionTagNoName,
            |name| LeakParseError::FunctionUnclosed {
              name: name.to_owned(),
            },
          )?;
          let mut arguments = JsonObject::new();
          while let Some((_, parameter)) = parameters.split_once(PARAMETER_OPEN) {
            let (key, parameter, after) = named_tag(
              parameter,
              PARAMETER_CLOSE,
              LeakParseError::ParameterTagUnended,
              LeakParseError::ParameterTagNoName,
              |key| LeakParseError::ParameterUnclosed {
                key: key.to_owned(),
              },
            )?;
            let raw = parameter.strip_prefix('\n').unwrap_or(parameter);
            let raw = raw.strip_suffix('\n').unwrap_or(raw);
            arguments.insert(key.to_owned(), json_or_string(raw));
            parameters = after;
          }
          calls.push(LeakedCall {
            name: name.to_owned(),
            arguments,
          });
          rest = function_after.trim_start();
        }
        Ok(close + TOOL_CALL_CLOSE.len())
      }
      // omp dialect/qwen-xml.ts:52-80 (`#drain`, `parseToolElement`).
      Self::QwenXml => {
        let Some(close) = body.find(TOOL_CALLS_CLOSE) else {
          return Err(::core::convert::Into::into(
            LeakParseError::ToolCallsUnclosed,
          ));
        };
        let mut section = &body[..close];
        while let Some(start) = section.find('<') {
          let element = &section[start + 1..];
          let Some(end) = element.find(['<', '>']) else {
            break;
          };
          if element[end..].starts_with('<') {
            section = &element[end..];
            continue;
          }
          section = &element[end + 1..];
          // omp skips an element that is not self-closing.
          let Some(tag) = element[..end].strip_suffix('/') else {
            continue;
          };
          let (name, mut attributes) = tag.split_at(name_len(tag));
          if name.is_empty()
            || !(attributes.is_empty() || attributes.starts_with(char::is_whitespace))
          {
            return Err(LeakParseError::ElementNoName);
          }
          let mut arguments = JsonObject::new();
          attributes = attributes.trim();
          while !attributes.is_empty() {
            let malformed = || LeakParseError::BadAttribute {
              name: name.to_owned(),
            };
            let (key, rest) = attributes.split_at(name_len(attributes));
            if key.is_empty() {
              return Err(malformed());
            }
            let rest = rest
              .trim_start()
              .strip_prefix('=')
              .ok_or_else(malformed)?
              .trim_start();
            let quote = rest
              .chars()
              .next()
              .filter(|&quote| matches!(quote, '"' | '\''))
              .ok_or_else(malformed)?;
            let value = &rest[1..];
            let value_end = value.find(quote).ok_or_else(malformed)?;
            arguments.insert(
              key.to_owned(),
              JsonValue::String(value[..value_end].to_owned()),
            );
            attributes = value[value_end + 1..].trim_start();
          }
          calls.push(LeakedCall {
            name: name.to_owned(),
            arguments,
          });
        }
        Ok(close + TOOL_CALLS_CLOSE.len())
      }
      Self::Kimi => {
        let mut at = 0;
        loop {
          let rest = &body[at..];
          let section_end = rest.find(KIMI_SECTION_END);
          let Some(call_start) = rest
            .find(KIMI_CALL_BEGIN)
            .filter(|call| section_end.is_none_or(|end| *call < end))
          else {
            let Some(end) = section_end else {
              return Err(::core::convert::Into::into(
                LeakParseError::KimiSectionUnended,
              ));
            };
            return Ok(at + end + KIMI_SECTION_END.len());
          };
          let header = &rest[call_start + KIMI_CALL_BEGIN.len()..];
          let Some(header_end) = header.find(KIMI_ARGUMENT_BEGIN) else {
            return Err(::core::convert::Into::into(
              LeakParseError::KimiNoArgumentToken,
            ));
          };
          let id = header[..header_end].trim();
          let before_index = id.split(':').next().unwrap_or(id);
          let name = before_index
            .rsplit('.')
            .next()
            .unwrap_or(before_index)
            .trim();
          if name.is_empty() {
            return Err(LeakParseError::KimiNoName);
          }
          let raw = &header[header_end + KIMI_ARGUMENT_BEGIN.len()..];
          let Some(raw_end) = raw.find(KIMI_CALL_END) else {
            return Err(::core::convert::Into::into(
              LeakParseError::KimiCallUnended {
                name: name.to_owned(),
              },
            ));
          };
          calls.push(LeakedCall {
            name: name.to_owned(),
            arguments: parse_object(&raw[..raw_end])?,
          });
          at = body.len() - raw.len() + raw_end + KIMI_CALL_END.len();
        }
      }
      Self::Dsml => {
        let mut rest = body;
        loop {
          rest = rest.trim_start();
          if let Some(after) =
            dsml_tag(rest, "</", "tool_calls").and_then(|tag| tag.strip_prefix('>'))
          {
            return Ok(body.len() - after.len());
          }
          let Some(invoke) = dsml_tag(rest, "<", "invoke") else {
            let mut chars = rest.chars();
            if chars.next().is_none() {
              return Err(LeakParseError::DsmlSectionUnclosed);
            }
            rest = chars.as_str();
            continue;
          };
          let Some(tag_end) = invoke.find('>') else {
            return Err(::core::convert::Into::into(
              LeakParseError::DsmlInvokeTagUnended,
            ));
          };
          let Some(name) = attribute(&invoke[..tag_end], "name").filter(|name| !name.is_empty())
          else {
            return Err(::core::convert::Into::into(
              LeakParseError::DsmlInvokeNoName,
            ));
          };
          let mut arguments = JsonObject::new();
          rest = &invoke[tag_end + 1..];
          loop {
            rest = rest.trim_start();
            if let Some(after) =
              dsml_tag(rest, "</", "invoke").and_then(|tag| tag.strip_prefix('>'))
            {
              rest = after;
              break;
            }
            let Some(parameter) = dsml_tag(rest, "<", "parameter") else {
              let mut chars = rest.chars();
              if chars.next().is_none() {
                return Err(LeakParseError::DsmlInvokeUnclosed {
                  name: name.to_owned(),
                });
              }
              rest = chars.as_str();
              continue;
            };
            let Some(tag_end) = parameter.find('>') else {
              return Err(::core::convert::Into::into(
                LeakParseError::DsmlParameterTagUnended,
              ));
            };
            let tag = &parameter[..tag_end];
            let Some(key) = attribute(tag, "name").filter(|key| !key.is_empty()) else {
              return Err(::core::convert::Into::into(
                LeakParseError::DsmlParameterNoName {
                  name: name.to_owned(),
                },
              ));
            };
            let value = &parameter[tag_end + 1..];
            let Some((raw_end, after)) = value.match_indices("</").find_map(|(at, _)| {
              dsml_tag(&value[at..], "</", "parameter")
                .and_then(|tag| tag.strip_prefix('>'))
                .map(|after| (at, after))
            }) else {
              return Err(::core::convert::Into::into(
                LeakParseError::ParameterUnclosed {
                  key: key.to_owned(),
                },
              ));
            };
            let raw = &value[..raw_end];
            let value = if attribute(tag, "string") == Some("false") {
              json_or_string(raw)
            } else {
              JsonValue::String(raw.to_owned())
            };
            arguments.insert(key.to_owned(), value);
            rest = after;
          }
          calls.push(LeakedCall {
            name: name.to_owned(),
            arguments,
          });
        }
      }
    }
  }
}

/// One rebuilt call.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LeakedCall {
  /// The name of the tool.
  pub(crate) name: String,
  /// The arguments of the call.
  pub(crate) arguments: JsonObject,
}

/// What the scan found in a text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Leak {
  /// No tool-call markup.
  None,
  /// Every leaked call parsed: the calls in text order, and the text with
  /// each markup section removed (trimmed).
  Calls {
    /// The family of the markup.
    markup: Markup,
    /// The rebuilt calls, in text order.
    calls: Vec<LeakedCall>,
    /// The text without the markup sections, trimmed.
    text: String,
  },
  /// Markup was found but a call in it did not parse (unclosed section, bad
  /// JSON, no name): the markup family and a short reason.
  Broken {
    /// The family of the markup.
    markup: Markup,
    /// Why the call does not parse.
    reason: LeakParseError,
  },
}

/// Finds tool calls that a model wrote as markup in `text`.
///
/// The scan reads the first markup family it finds. It ignores markup of
/// other families. It ignores markup in a code fence (```` ``` ```` or
/// `~~~`, to the close fence or the end of the text) and in an inline code
/// span. A section that is not closed, a call that has no name, arguments
/// that are not a JSON object, or a section that has no call give
/// [`Leak::Broken`].
pub(crate) fn scan(text: &str) -> Leak {
  let mut family = None;
  let mut calls = Vec::new();
  let mut kept = String::new();
  let mut copied = 0;
  let mut cursor = 0;
  while let Some(offset) = text[cursor..].find(['<', '`', '~']) {
    let at = cursor + offset;
    let rest = &text[at..];
    // omp utils/dsml-leak.ts:26 (`QUOTED_CODE_PATTERN`).
    if rest.starts_with("```") || rest.starts_with("~~~") {
      cursor = rest[3..]
        .find(&rest[..3])
        .map_or(text.len(), |end| at + 3 + end + 3);
      continue;
    }
    if let Some(span) = rest.strip_prefix('`') {
      cursor = span
        .find(['`', '\n'])
        .filter(|&end| span[end..].starts_with('`'))
        .map_or(at + 1, |end| at + end + 2);
      continue;
    }
    let opened = if let Some(body) = rest.strip_prefix(TOOL_CALL_OPEN) {
      let markup = if body.trim_start().starts_with(FUNCTION_OPEN) {
        Markup::Qwen3
      } else {
        Markup::Hermes
      };
      Some((markup, TOOL_CALL_OPEN.len()))
    } else if rest.starts_with(TOOL_CALLS_OPEN) {
      Some((Markup::QwenXml, TOOL_CALLS_OPEN.len()))
    } else if rest.starts_with(KIMI_SECTION_BEGIN) {
      Some((Markup::Kimi, KIMI_SECTION_BEGIN.len()))
    } else if let Some(body) =
      dsml_tag(rest, "<", "tool_calls").and_then(|tag| tag.strip_prefix('>'))
    {
      Some((Markup::Dsml, rest.len() - body.len()))
    } else if dsml_tag(rest, "<", "invoke").is_some() || dsml_tag(rest, "<", "parameter").is_some()
    {
      // omp deepseek.ts:228-230 (`BARE_DSML_OPEN`): the tool_calls
      // wrapper is missing, so the section starts at this tag.
      Some((Markup::Dsml, 0))
    } else {
      None
    };
    let Some((markup, open_len)) = opened else {
      cursor = at + 1;
      continue;
    };
    if family.is_some_and(|family| family != markup) {
      cursor = at + open_len.max(1);
      continue;
    }
    family = Some(markup);
    let found = calls.len();
    let section_len = match markup.section(&rest[open_len..], &mut calls) {
      Ok(section_len) => section_len,
      Err(reason) => return Leak::Broken { markup, reason },
    };
    if calls.len() == found {
      return Leak::Broken {
        markup,
        reason: LeakParseError::NoCall,
      };
    }
    kept.push_str(&text[copied..at]);
    copied = at + open_len + section_len;
    cursor = copied;
  }
  let Some(markup) = family else {
    return Leak::None;
  };
  kept.push_str(&text[copied..]);
  kept.truncate(kept.trim_end().len());
  kept.replace_range(..kept.len() - kept.trim_start().len(), "");
  Leak::Calls {
    markup,
    calls,
    text: kept,
  }
}

fn named_tag<'a>(
  text: &'a str,
  close: &str,
  unended: LeakParseError,
  unnamed: LeakParseError,
  unclosed: impl FnOnce(&str) -> LeakParseError,
) -> Result<(&'a str, &'a str, &'a str), LeakParseError> {
  let Some((name, rest)) = text.split_once('>') else {
    return Err(::core::convert::Into::into(unended));
  };
  let name = name.trim();
  if name.is_empty() {
    return Err(unnamed);
  }
  let Some((body, after)) = rest.split_once(close) else {
    return Err(::core::convert::Into::into(unclosed(name)));
  };
  Ok((name, body, after))
}

/// The text after a DSML tag start: `open` (`<` or `</`), a pipe, `DSML`, a
/// pipe and `kind`. Each pipe is fullwidth or ASCII.
fn dsml_tag<'a>(text: &'a str, open: &str, kind: &str) -> Option<&'a str> {
  text
    .strip_prefix(open)?
    .strip_prefix(DSML_PIPES)?
    .strip_prefix("DSML")?
    .strip_prefix(DSML_PIPES)?
    .strip_prefix(kind)
}

/// The value of the attribute `key="value"` in a tag. A whitespace comes
/// before the key (omp deepseek.ts:858-860).
fn attribute<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
  tag.match_indices(key).find_map(|(at, _)| {
    if !tag[..at].ends_with(char::is_whitespace) {
      return None;
    }
    let value = tag[at + key.len()..].strip_prefix("=\"")?;
    value.find('"').map(|end| &value[..end])
  })
}

/// The byte length of the name at the start of `text`: a letter or `_`, then
/// letters, digits, `_`, `.` or `-` (omp qwen-xml.ts:6-7). Zero when `text`
/// does not start with a name.
fn name_len(text: &str) -> usize {
  if !text.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_') {
    return 0;
  }
  text
    .find(|next: char| !(next.is_ascii_alphanumeric() || matches!(next, '_' | '.' | '-')))
    .unwrap_or(text.len())
}

/// Tool-call arguments as a JSON object. Empty text gives an empty object
/// (omp utils/tool-call-arguments.ts:5-13).
fn parse_object(raw: &str) -> Result<JsonObject, LeakParseError> {
  let raw = raw.trim();
  if raw.is_empty() {
    return Ok(JsonObject::new());
  }
  let value =
    parse_json_with_repair(raw).map_err(|source| LeakParseError::ArgumentsNotJson { source })?;
  let JsonValue::Object(arguments) = value else {
    return Err(LeakParseError::ArgumentsNotAnObject);
  };
  Ok(arguments)
}

/// An argument value: the JSON value when `raw` parses as JSON, else `raw`
/// as a string (omp deepseek.ts:897-906).
fn json_or_string(raw: &str) -> JsonValue {
  let trimmed = raw.trim();
  if trimmed.is_empty() {
    return JsonValue::String(raw.to_owned());
  }
  parse_json_with_repair(trimmed).unwrap_or_else(|_| JsonValue::String(raw.to_owned()))
}

#[cfg(test)]
#[path = "leak_tests.rs"]
mod tests;
