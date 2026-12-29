use eukhe_types::pi_ai::{AssistantContentBlock, AssistantMessage, JsonObject, JsonValue};

use crate::execution::documents::{EDIT_ALIASES, EDIT_TOOL_NAME, PATH_ALIASES, WRITE_ALIASES};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Output {
  pub(super) scope: String,
  pub(super) path: Option<String>,
  pub(super) content: String,
}

impl Output {
  pub(super) fn origin(&self) -> String {
    if let Some(path) = self.path.as_deref() {
      format!("{} on {path}", self.scope)
    } else {
      self.scope.clone()
    }
  }
}

pub(super) fn outputs(message: &AssistantMessage) -> Vec<Output> {
  let mut result = Vec::new();
  let mut text = None;
  let mut thinking = None;
  for block in &message.content {
    let (stream, chunk): (&mut Option<String>, &str) = match block {
      AssistantContentBlock::Text(block) => (&mut text, &block.text),
      AssistantContentBlock::Thinking(block) => (&mut thinking, &block.thinking),
      AssistantContentBlock::ToolCall(call) => {
        result.extend(tool_outputs(&call.name, &call.arguments, Phase::Complete));
        continue;
      }
    };
    if let Some(content) = stream {
      content.push_str("\n\n");
      content.push_str(chunk);
    } else {
      *stream = Some(chunk.to_owned());
    }
  }
  for (scope, stream) in [("text", text), ("thinking", thinking)] {
    if let Some(content) = stream.filter(|s| !s.trim().is_empty()) {
      result.push(Output {
        scope: scope.to_owned(),
        path: None,
        content,
      });
    }
  }
  result
}

fn argument<'a>(args: &'a JsonObject, key: &str, aliases: &[&str]) -> Option<&'a str> {
  args
    .get(key)
    .or_else(|| aliases.iter().find_map(|alias| args.get(*alias)))
    .and_then(JsonValue::as_str)
}

fn argument_path<'a>(
  mut fields: impl Iterator<Item = (&'a String, &'a JsonValue)>,
) -> Option<&'a str> {
  fields.find_map(|(key, value)| {
    let key = key.as_bytes();
    if key
      .last_chunk::<4>()
      .is_some_and(|s| s.eq_ignore_ascii_case(b"path"))
    {
      return value.as_str().map(str::trim).filter(|s| !s.is_empty());
    }
    if key
      .last_chunk::<5>()
      .is_some_and(|s| s.eq_ignore_ascii_case(b"paths"))
    {
      return value
        .as_array()?
        .iter()
        .filter_map(JsonValue::as_str)
        .map(str::trim)
        .find(|s| !s.is_empty());
    }
    None
  })
}

fn normalized(mut path: String) -> String {
  if path.contains('\\') {
    path = path.replace('\\', "/");
  }
  if path.starts_with("./") {
    path.drain(..2);
  }
  path
}

#[derive(Clone, Copy)]
pub(super) enum Phase {
  Delta,
  Complete,
}

pub(super) fn tool_outputs(name: &str, arguments: &JsonObject, phase: Phase) -> Vec<Output> {
  if name == EDIT_TOOL_NAME {
    let Some(input) = argument(arguments, "input", EDIT_ALIASES) else {
      return Vec::new();
    };
    return eukhe_docs::section_digests(input)
      .into_iter()
      .map(|(path, content)| Output {
        scope: format!("tool:{name}"),
        path: Some(normalized(path)),
        content,
      })
      .collect();
  }
  let mut settled = arguments.iter();
  let pending = match phase {
    Phase::Delta => settled.next_back().map(|(key, _)| key.as_str()),
    Phase::Complete => None,
  };
  let (path, content) = if name == "write" {
    let Some(content) = argument(arguments, "content", WRITE_ALIASES) else {
      return Vec::new();
    };
    let path = match pending {
      Some(key) if key == "path" || PATH_ALIASES.contains(&key) => None,
      _ => argument(arguments, "path", PATH_ALIASES),
    };
    (path, content.to_owned())
  } else {
    (
      argument_path(settled),
      serde_json::to_string(arguments).expect("JSON objects have string keys"),
    )
  };
  vec![Output {
    scope: format!("tool:{name}"),
    path: path.map(|s| normalized(s.trim().to_owned())),
    content,
  }]
}

#[cfg(test)]
#[path = "outputs_tests.rs"]
mod tests;
