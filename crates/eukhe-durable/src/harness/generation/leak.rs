use eukhe_ai::utils::json_parse::{parse_json_with_repair, JsonSyntaxError};
use eukhe_types::pi_ai::{JsonObject, JsonValue};

const TOOL_CALL_OPEN: &str = "<tool_call>";
const TOOL_CALL_CLOSE: &str = "</tool_call>";
const FUNCTION_OPEN: &str = "<function=";
const FUNCTION_CLOSE: &str = "</function>";
const PARAMETER_OPEN: &str = "<parameter=";
const PARAMETER_CLOSE: &str = "</parameter>";
const TOOL_CALLS_OPEN: &str = "<tool_calls>";
const TOOL_CALLS_CLOSE: &str = "</tool_calls>";
const KIMI_SECTION_BEGIN: &str = "<|tool_calls_section_begin|>";
const KIMI_SECTION_END: &str = "<|tool_calls_section_end|>";
const KIMI_CALL_BEGIN: &str = "<|tool_call_begin|>";
const KIMI_CALL_END: &str = "<|tool_call_end|>";
const KIMI_ARGUMENT_BEGIN: &str = "<|tool_call_argument_begin|>";
const DSML_PIPES: [char; 2] = ['｜', '|'];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Markup {
  Hermes,
  Qwen3,
  QwenXml,
  Kimi,
  Dsml,
}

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
  #[error("it names no offered tool {name:?}")]
  UnknownTool { name: String },
}

impl Markup {
  pub(crate) fn as_str(self) -> &'static str {
    match self {
      Self::Hermes => "hermes",
      Self::Qwen3 => "qwen3",
      Self::QwenXml => "qwen-xml",
      Self::Kimi => "kimi",
      Self::Dsml => "dsml",
    }
  }

  #[allow(clippy::too_many_lines)] // One arm per family, as omp has one scanner per dialect.
  fn section(self, body: &str, calls: &mut Vec<LeakedCall>) -> Result<usize, LeakParseError> {
    match self {
      Self::Hermes => {
        let close = body
          .find(TOOL_CALL_CLOSE)
          .ok_or(LeakParseError::ToolCallUnclosed)?;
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
      Self::Qwen3 => {
        let close = body
          .find(TOOL_CALL_CLOSE)
          .ok_or(LeakParseError::ToolCallUnclosed)?;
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
      Self::QwenXml => {
        let close = body
          .find(TOOL_CALLS_CLOSE)
          .ok_or(LeakParseError::ToolCallsUnclosed)?;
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
            let end = section_end.ok_or(LeakParseError::KimiSectionUnended)?;
            return Ok(at + end + KIMI_SECTION_END.len());
          };
          let header = &rest[call_start + KIMI_CALL_BEGIN.len()..];
          let header_end = header
            .find(KIMI_ARGUMENT_BEGIN)
            .ok_or(LeakParseError::KimiNoArgumentToken)?;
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
          let raw_end = raw
            .find(KIMI_CALL_END)
            .ok_or_else(|| LeakParseError::KimiCallUnended {
              name: name.to_owned(),
            })?;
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
          let tag_end = invoke
            .find('>')
            .ok_or(LeakParseError::DsmlInvokeTagUnended)?;
          let name = attribute(&invoke[..tag_end], "name")
            .filter(|name| !name.is_empty())
            .ok_or(LeakParseError::DsmlInvokeNoName)?;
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
            let tag_end = parameter
              .find('>')
              .ok_or(LeakParseError::DsmlParameterTagUnended)?;
            let tag = &parameter[..tag_end];
            let key = attribute(tag, "name")
              .filter(|key| !key.is_empty())
              .ok_or_else(|| LeakParseError::DsmlParameterNoName {
                name: name.to_owned(),
              })?;
            let value = &parameter[tag_end + 1..];
            let (raw_end, after) = value
              .match_indices("</")
              .find_map(|(at, _)| {
                dsml_tag(&value[at..], "</", "parameter")
                  .and_then(|tag| tag.strip_prefix('>'))
                  .map(|after| (at, after))
              })
              .ok_or_else(|| LeakParseError::ParameterUnclosed {
                key: key.to_owned(),
              })?;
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

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LeakedCall {
  pub(crate) name: String,
  pub(crate) arguments: JsonObject,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Leak {
  None,
  Calls {
    markup: Markup,
    calls: Vec<LeakedCall>,
    text: String,
  },
  Broken {
    markup: Markup,
    reason: LeakParseError,
  },
}

pub(crate) fn scan(text: &str) -> Leak {
  let mut family = None;
  let mut calls = Vec::new();
  let mut kept = String::new();
  let mut copied = 0;
  let mut cursor = 0;
  while let Some(offset) = text[cursor..].find(['<', '`', '~']) {
    let at = cursor + offset;
    let rest = &text[at..];
    if rest.starts_with("```") || rest.starts_with("~~~") {
      cursor = rest[3..]
        .find(&rest[..3])
        .map_or(text.len(), |end| at + 3 + end + 3);
      continue;
    }
    if let Some(span) = rest.strip_prefix('`') {
      cursor = match span.find(['`', '\n']) {
        Some(end) if span[end..].starts_with('`') => at + end + 2,
        Some(_) | None => at + 1,
      };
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
  let (name, rest) = text.split_once('>').ok_or(unended)?;
  let name = name.trim();
  if name.is_empty() {
    return Err(unnamed);
  }
  let (body, after) = rest.split_once(close).ok_or_else(|| unclosed(name))?;
  Ok((name, body, after))
}

fn dsml_tag<'a>(text: &'a str, open: &str, kind: &str) -> Option<&'a str> {
  text
    .strip_prefix(open)?
    .strip_prefix(DSML_PIPES)?
    .strip_prefix("DSML")?
    .strip_prefix(DSML_PIPES)?
    .strip_prefix(kind)
}

fn attribute<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
  tag.match_indices(key).find_map(|(at, _)| {
    if !tag[..at].ends_with(char::is_whitespace) {
      return None;
    }
    let value = tag[at + key.len()..].strip_prefix("=\"")?;
    value.find('"').map(|end| &value[..end])
  })
}

fn name_len(text: &str) -> usize {
  if !text.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_') {
    return 0;
  }
  text
    .find(|next: char| !(next.is_ascii_alphanumeric() || matches!(next, '_' | '.' | '-')))
    .unwrap_or(text.len())
}

fn parse_object(raw: &str) -> Result<JsonObject, LeakParseError> {
  let raw = raw.trim();
  if raw.is_empty() {
    return Ok(JsonObject::new());
  }
  match parse_json_with_repair(raw) {
    Ok(JsonValue::Object(arguments)) => Ok(arguments),
    Ok(
      JsonValue::Null
      | JsonValue::Bool(_)
      | JsonValue::Number(_)
      | JsonValue::String(_)
      | JsonValue::Array(_),
    ) => Err(LeakParseError::ArgumentsNotAnObject),
    Err(source) => Err(LeakParseError::ArgumentsNotJson { source }),
  }
}

fn json_or_string(raw: &str) -> JsonValue {
  let trimmed = raw.trim();
  if trimmed.is_empty() {
    return JsonValue::String(raw.to_owned());
  }
  parse_json_with_repair(trimmed).unwrap_or_else(|_| JsonValue::String(raw.to_owned()))
}

#[cfg(test)]
mod tests {
  use eukhe_ai::utils::json_parse::parse_json_with_repair;
  use eukhe_types::pi_ai::JsonValue;
  use serde_json::json;

  use super::{scan, Leak, LeakedCall, Markup};

  fn call(name: &str, arguments: JsonValue) -> LeakedCall {
    let JsonValue::Object(arguments) = arguments else {
      panic!("the test arguments must be a JSON object")
    };
    LeakedCall {
      name: name.to_owned(),
      arguments,
    }
  }

  fn scan_broken(text: &str) -> (Markup, String) {
    match scan(text) {
      Leak::Broken { markup, reason } => (markup, reason.to_string()),
      other @ (Leak::None | Leak::Calls { .. }) => panic!("not broken: {other:?}"),
    }
  }

  fn broken(markup: Markup, reason: &str) -> (Markup, String) {
    (markup, reason.to_owned())
  }

  #[test]
  fn names_each_markup_family() {
    assert_eq!(
      [
        Markup::Hermes,
        Markup::Qwen3,
        Markup::QwenXml,
        Markup::Kimi,
        Markup::Dsml
      ]
      .map(Markup::as_str),
      ["hermes", "qwen3", "qwen-xml", "kimi", "dsml"]
    );
  }

  #[test]
  fn plain_text_is_no_leak() {
    assert_eq!(scan("If a < b and c > d, run `ls` ~ done."), Leak::None);
    assert_eq!(scan(""), Leak::None);
  }

  #[test]
  fn rebuilds_a_hermes_call_and_keeps_the_text_around_it() {
    let text = "Let me look.\n<tool_call>\n{\"name\": \"read\", \"arguments\": {\"path\": \"src/lib.rs\"}}\n</tool_call>\nThen I will edit it.";
    assert_eq!(
      scan(text),
      Leak::Calls {
        markup: Markup::Hermes,
        calls: vec![call("read", json!({"path": "src/lib.rs"}))],
        text: "Let me look.\n\nThen I will edit it.".to_owned(),
      }
    );
  }

  #[test]
  fn rebuilds_two_hermes_sections_with_string_arguments_and_parameters_key() {
    let text = concat!(
      r#"<tool_call>{"name": "bash", "arguments": "{\"command\": \"ls\"}"}</tool_call>"#,
      "\n",
      r#"<tool_call>{"name": "read", "parameters": {"path": "a.rs"}}</tool_call>"#,
    );
    assert_eq!(
      scan(text),
      Leak::Calls {
        markup: Markup::Hermes,
        calls: vec![
          call("bash", json!({"command": "ls"})),
          call("read", json!({"path": "a.rs"})),
        ],
        text: String::new(),
      }
    );
  }

  #[test]
  fn rebuilds_two_qwen3_xml_calls_in_one_section() {
    let text = "Checking.\n<tool_call>\n<function=bash>\n<parameter=command>\nls -la\n</parameter>\n<parameter=timeout>\n30\n</parameter>\n</function>\n<function=read>\n<parameter=path>\nsrc/main.rs\n</parameter>\n</function>\n</tool_call>";
    assert_eq!(
      scan(text),
      Leak::Calls {
        markup: Markup::Qwen3,
        calls: vec![
          call("bash", json!({"command": "ls -la", "timeout": 30})),
          call("read", json!({"path": "src/main.rs"})),
        ],
        text: "Checking.".to_owned(),
      }
    );
  }

  #[test]
  fn rebuilds_two_qwen_xml_elements_in_one_section() {
    let text = "<tool_calls><read path=\"a.rs\"/>\n<bash command='ls -la' />\n</tool_calls>Done.";
    assert_eq!(
      scan(text),
      Leak::Calls {
        markup: Markup::QwenXml,
        calls: vec![
          call("read", json!({"path": "a.rs"})),
          call("bash", json!({"command": "ls -la"})),
        ],
        text: "Done.".to_owned(),
      }
    );
  }

  #[test]
  fn rebuilds_two_kimi_calls_in_one_section() {
    let text = "I will read and list.\n<|tool_calls_section_begin|><|tool_call_begin|>functions.read:0<|tool_call_argument_begin|>{\"path\": \"a.rs\"}<|tool_call_end|><|tool_call_begin|>functions.bash:1<|tool_call_argument_begin|>{\"command\": \"ls\"}<|tool_call_end|><|tool_calls_section_end|>";
    assert_eq!(
      scan(text),
      Leak::Calls {
        markup: Markup::Kimi,
        calls: vec![
          call("read", json!({"path": "a.rs"})),
          call("bash", json!({"command": "ls"})),
        ],
        text: "I will read and list.".to_owned(),
      }
    );
  }

  #[test]
  fn rebuilds_a_dsml_call_with_fullwidth_pipes() {
    let text = "Run it.\n<｜DSML｜tool_calls>\n<｜DSML｜invoke name=\"bash\">\n<｜DSML｜parameter name=\"command\" string=\"true\">ls -la</｜DSML｜parameter>\n<｜DSML｜parameter name=\"timeout\" string=\"false\">30</｜DSML｜parameter>\n</｜DSML｜invoke>\n</｜DSML｜tool_calls>";
    assert_eq!(
      scan(text),
      Leak::Calls {
        markup: Markup::Dsml,
        calls: vec![call("bash", json!({"command": "ls -la", "timeout": 30}))],
        text: "Run it.".to_owned(),
      }
    );
  }

  #[test]
  fn rebuilds_two_dsml_calls_with_ascii_pipes() {
    let text = "<|DSML|tool_calls><|DSML|invoke name=\"read\"><|DSML|parameter name=\"path\">42</|DSML|parameter></|DSML|invoke><|DSML|invoke name=\"bash\"><|DSML|parameter name=\"command\" string=\"true\">ls</|DSML|parameter></|DSML|invoke></|DSML|tool_calls> Done.";
    assert_eq!(
      scan(text),
      Leak::Calls {
        markup: Markup::Dsml,
        calls: vec![
          call("read", json!({"path": "42"})),
          call("bash", json!({"command": "ls"})),
        ],
        text: "Done.".to_owned(),
      }
    );
  }

  #[test]
  fn ignores_markup_in_fences_and_code_spans() {
    let text = "Use this format:\n```\n<tool_call>{\"name\": \"bash\"}</tool_call>\n```\nand `<tool_calls>` too.";
    assert_eq!(scan(text), Leak::None);
    assert_eq!(scan("~~~\n<|tool_calls_section_begin|>"), Leak::None);
  }

  #[test]
  fn finds_a_leak_after_a_fence() {
    let text = "```\n<tool_call>{}</tool_call>\n```\n<tool_call>{\"name\": \"bash\", \"arguments\": {}}</tool_call>";
    assert_eq!(
      scan(text),
      Leak::Calls {
        markup: Markup::Hermes,
        calls: vec![call("bash", json!({}))],
        text: "```\n<tool_call>{}</tool_call>\n```".to_owned(),
      }
    );
  }

  #[test]
  fn scans_only_the_first_family() {
    let text = "<tool_call>{\"name\": \"a\", \"arguments\": {}}</tool_call> <|tool_calls_section_begin|>junk";
    assert_eq!(
      scan(text),
      Leak::Calls {
        markup: Markup::Hermes,
        calls: vec![call("a", json!({}))],
        text: "<|tool_calls_section_begin|>junk".to_owned(),
      }
    );
  }

  #[test]
  fn broken_hermes_calls() {
    let bad_json = parse_json_with_repair("{\"name\": \"bash\", \"arguments\": {}").unwrap_err();
    assert_eq!(
      [
        "<tool_call>{\"name\": \"bash\"",
        "<tool_call>{\"name\": \"bash\", \"arguments\": {}</tool_call>",
        "<tool_call>[1]</tool_call>",
        "<tool_call>{\"arguments\": {}}</tool_call>",
        "<tool_call>{\"name\": \"\"}</tool_call>",
        "<tool_call>{\"name\": \"bash\", \"arguments\": [1]}</tool_call>",
        "<tool_call>{\"name\": \"bash\", \"arguments\": \"[1]\"}</tool_call>",
      ]
      .map(scan_broken),
      [
        broken(Markup::Hermes, "the <tool_call> section has no close tag"),
        broken(
          Markup::Hermes,
          &format!("the tool call is not valid JSON: {bad_json}")
        ),
        broken(Markup::Hermes, "the tool call is not a JSON object"),
        broken(Markup::Hermes, "the tool call has no name"),
        broken(Markup::Hermes, "the tool call has no name"),
        broken(
          Markup::Hermes,
          "the tool call arguments are not a JSON object"
        ),
        broken(
          Markup::Hermes,
          "the tool call arguments are not a JSON object"
        ),
      ]
    );
  }

  #[test]
  fn broken_qwen3_calls() {
    assert_eq!(
      [
        "<tool_call><function=bash><parameter=command>ls</parameter></function>",
        "<tool_call><function=bash><parameter=command>ls</parameter></tool_call>",
        "<tool_call><function=><parameter=a>1</parameter></function></tool_call>",
        "<tool_call><function=bash><parameter=command>ls</function></tool_call>",
      ]
      .map(scan_broken),
      [
        broken(Markup::Qwen3, "the <tool_call> section has no close tag"),
        broken(Markup::Qwen3, "the function bash has no close tag"),
        broken(Markup::Qwen3, "the <function=> tag has no name"),
        broken(Markup::Qwen3, "the parameter command has no close tag"),
      ]
    );
  }

  #[test]
  fn broken_qwen_xml_sections() {
    assert_eq!(
      [
        "<tool_calls><read path=\"a\"/>",
        "<tool_calls></tool_calls>",
        "<tool_calls><9x a=\"b\"/></tool_calls>",
        "<tool_calls><read path=a/></tool_calls>",
      ]
      .map(scan_broken),
      [
        broken(Markup::QwenXml, "the <tool_calls> section has no close tag"),
        broken(Markup::QwenXml, "the tool-call section has no call"),
        broken(Markup::QwenXml, "a <tool_calls> element has no tool name"),
        broken(Markup::QwenXml, "the read element has a bad attribute"),
      ]
    );
  }

  #[test]
  fn broken_kimi_sections() {
    assert_eq!(
            [
                "<|tool_calls_section_begin|><|tool_call_begin|>functions.read:0<|tool_call_argument_begin|>{}<|tool_call_end|>",
                "<|tool_calls_section_begin|><|tool_call_begin|>functions.read:0<|tool_calls_section_end|>",
                "<|tool_calls_section_begin|><|tool_call_begin|>functions.read:0<|tool_call_argument_begin|>{}",
                "<|tool_calls_section_begin|><|tool_call_begin|>functions.:0<|tool_call_argument_begin|>{}<|tool_call_end|><|tool_calls_section_end|>",
                "<|tool_calls_section_begin|><|tool_call_begin|>functions.read:0<|tool_call_argument_begin|>[1]<|tool_call_end|><|tool_calls_section_end|>",
                "<|tool_calls_section_begin|><|tool_calls_section_end|>",
            ]
            .map(scan_broken),
            [
                broken(Markup::Kimi, "the Kimi tool-call section has no end token"),
                broken(Markup::Kimi, "a Kimi tool call has no argument token"),
                broken(Markup::Kimi, "the Kimi tool call read has no end token"),
                broken(Markup::Kimi, "a Kimi tool call has no name"),
                broken(Markup::Kimi, "the tool call arguments are not a JSON object"),
                broken(Markup::Kimi, "the tool-call section has no call"),
            ]
        );
  }

  #[test]
  fn broken_dsml_sections() {
    assert_eq!(
            [
                "<｜DSML｜tool_calls><｜DSML｜invoke></｜DSML｜invoke></｜DSML｜tool_calls>",
                "<|DSML|tool_calls><|DSML|invoke name=\"bash\"><|DSML|parameter name=\"command\">ls",
                "<|DSML|tool_calls><|DSML|invoke name=\"bash\"><|DSML|parameter>ls</|DSML|parameter></|DSML|invoke></|DSML|tool_calls>",
                "<|DSML|tool_calls><|DSML|invoke name=\"bash\">",
                "bash\n<｜DSML｜invoke name=\"bash\"><｜DSML｜parameter name=\"command\" string=\"true\">ls</｜DSML｜parameter></｜DSML｜invoke>",
                "<｜DSML｜tool_calls></｜DSML｜tool_calls>",
            ]
            .map(scan_broken),
            [
                broken(Markup::Dsml, "a DSML invoke has no name"),
                broken(Markup::Dsml, "the parameter command has no close tag"),
                broken(Markup::Dsml, "a parameter of bash has no name"),
                broken(Markup::Dsml, "the DSML invoke bash has no close tag"),
                broken(Markup::Dsml, "the DSML tool_calls section has no close tag"),
                broken(Markup::Dsml, "the tool-call section has no call"),
            ]
        );
  }
}
