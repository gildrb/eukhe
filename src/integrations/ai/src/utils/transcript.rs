use eukhe_types::pi_ai::{
  Context, IndexMap, JsonValue, Message, SystemContent, SystemMessage, TextContent, Tool,
  ToolReference, ToolSchema, TranscriptContext, UserContent, UserContentBlock, UserMessage,
};

use super::text::{get_system_message_text, MessageContent, DEFAULT_CONTENT_SEPARATOR};

pub trait TranscriptMessage {
  fn as_system_message(&self) -> Option<&SystemMessage>;
}

impl TranscriptMessage for Message {
  fn as_system_message(&self) -> Option<&SystemMessage> {
    self.as_system()
  }
}

impl<M: TranscriptMessage> TranscriptMessage for std::sync::Arc<M> {
  fn as_system_message(&self) -> Option<&SystemMessage> {
    M::as_system_message(self)
  }
}

#[must_use]
pub fn create_initial_system_message(
  system_prompt: Option<String>,
  tools: Option<Vec<Tool>>,
) -> Option<SystemMessage> {
  let has_system_prompt = system_prompt
    .as_ref()
    .is_some_and(|prompt| !prompt.is_empty());
  let has_tools = tools.as_ref().is_some_and(|tools| !tools.is_empty());
  if !has_system_prompt && !has_tools {
    return None;
  }
  Some(SystemMessage {
    content: SystemContent::Text(system_prompt.unwrap_or_default()),
    sections: None,
    tools_added: if has_tools { tools } else { None },
    tools_removed: None,
    timestamp: 0,
  })
}

#[must_use]
pub fn normalize_context(context: Context) -> TranscriptContext {
  let Context {
    system_prompt,
    messages,
    tools,
  } = context;
  let messages = if let Some(initial) = create_initial_system_message(system_prompt, tools) {
    let mut normalized = Vec::with_capacity(messages.len() + 1);
    normalized.push(Message::System(initial));
    normalized.extend(messages);
    normalized
  } else {
    messages
  };
  TranscriptContext::from_normalized_messages(messages)
}

#[must_use]
pub fn get_initial_system_message<M: TranscriptMessage>(messages: &[M]) -> Option<&SystemMessage> {
  messages
    .first()
    .and_then(TranscriptMessage::as_system_message)
}

#[must_use]
pub fn without_initial_system_message(messages: &[Message]) -> &[Message] {
  get_initial_system_message(messages).map_or(messages, |_| &messages[1..])
}

fn apply_tool_delta<'a>(tools: &mut IndexMap<&'a str, &'a Tool>, message: &'a SystemMessage) {
  for tool in message.tools_removed.iter().flatten() {
    tools.shift_remove(tool.name.as_str());
  }
  for tool in message.tools_added.iter().flatten() {
    tools.insert(&tool.name, tool);
  }
}

#[must_use]
pub fn get_current_tools<M: TranscriptMessage>(messages: &[M]) -> Vec<Tool> {
  let mut tools: IndexMap<&str, &Tool> = IndexMap::new();
  for message in messages {
    let Some(message) = message.as_system_message() else {
      continue;
    };
    apply_tool_delta(&mut tools, message);
  }
  tools.into_values().cloned().collect()
}

#[must_use]
pub fn get_current_system_message<M: TranscriptMessage>(messages: &[M]) -> Option<SystemMessage> {
  fold_system(
    messages
      .iter()
      .filter_map(TranscriptMessage::as_system_message),
  )
}

fn fold_system<'a>(messages: impl Iterator<Item = &'a SystemMessage>) -> Option<SystemMessage> {
  let mut content = String::new();
  let mut sections: IndexMap<&str, &str> = IndexMap::new();
  let mut tools: IndexMap<&str, &Tool> = IndexMap::new();
  let mut timestamp: Option<u64> = None;
  for message in messages {
    timestamp.get_or_insert(message.timestamp);
    let text = message.content.content_text(DEFAULT_CONTENT_SEPARATOR);
    if !text.is_empty() {
      if !content.is_empty() {
        content.push_str("\n\n");
      }
      content.push_str(&text);
    }
    for (name, value) in message.sections.iter().flatten() {
      if let Some(value) = value {
        sections.insert(name, value);
      } else {
        sections.shift_remove(name.as_str());
      }
    }
    apply_tool_delta(&mut tools, message);
  }
  let timestamp = timestamp?;
  let tools: Vec<Tool> = tools.into_values().cloned().collect();
  Some(SystemMessage {
    content: SystemContent::Text(content),
    sections: (!sections.is_empty()).then(|| {
      sections
        .into_iter()
        .map(|(name, value)| (name.to_owned(), Some(value.to_owned())))
        .collect()
    }),
    tools_added: (!tools.is_empty()).then_some(tools),
    tools_removed: None,
    timestamp,
  })
}

#[must_use]
pub fn get_current_system_prompt<M: TranscriptMessage>(messages: &[M]) -> String {
  get_current_system_message(messages)
    .map_or_else(String::new, |message| get_system_message_text(&message))
}

fn is_agent_injection(message: &SystemMessage) -> bool {
  let text = message.content.content_text(DEFAULT_CONTENT_SEPARATOR);
  let text = text.trim_start();
  text.starts_with("<system-interrupt") || text.starts_with("<system-reminder")
}

fn system_as_user(message: &SystemMessage) -> Message {
  let blocks = match &message.content {
    SystemContent::Text(text) => vec![UserContentBlock::Text(TextContent::new(text.as_str()))],
    SystemContent::Blocks(blocks) => blocks
      .iter()
      .map(|block| UserContentBlock::Text(TextContent::new(block.text.clone())))
      .collect(),
  };
  Message::User(UserMessage {
    content: UserContent::Blocks(blocks),
    timestamp: message.timestamp,
  })
}

/// Rebuild the transcript for APIs without mid-conversation system messages:
/// prompt updates fold into the leading system message, while rule
/// injections stay in place as user messages.
#[must_use]
pub fn collapse_system_messages(context: TranscriptContext) -> TranscriptContext {
  let messages = context.messages();
  let head = fold_system(
    messages
      .iter()
      .filter_map(Message::as_system)
      .filter(|system| !is_agent_injection(system)),
  );
  if head.as_ref() == get_initial_system_message(messages)
    && !without_initial_system_message(messages)
      .iter()
      .any(|message| message.as_system().is_some())
  {
    return context;
  }
  let rest = messages.iter().filter_map(|message| match message {
    Message::System(system) if is_agent_injection(system) => Some(system_as_user(system)),
    Message::System(_) => None,
    other => Some(other.clone()),
  });
  let messages = head.into_iter().map(Message::System).chain(rest).collect();
  TranscriptContext::from_normalized_messages(messages)
}

#[must_use]
pub fn resolve_transcript(
  context: TranscriptContext,
  supports_mid_convo_system_messages: Option<bool>,
) -> TranscriptContext {
  if supports_mid_convo_system_messages == Some(true) {
    context
  } else {
    collapse_system_messages(context)
  }
}

#[must_use]
pub fn to_tool_declaration(tool: &Tool) -> Tool {
  Tool {
    name: tool.name.clone(),
    description: tool.description.clone(),
    parameters: ToolSchema::from(tool.parameters.json().clone()),
    constrained_sampling: tool.constrained_sampling.clone(),
    priority: tool.priority,
  }
}

fn json_equal_ordered(left: &JsonValue, right: &JsonValue) -> bool {
  if let (JsonValue::Object(left), JsonValue::Object(right)) = (left, right) {
    left.len() == right.len()
      && left
        .iter()
        .zip(right)
        .all(|((left_key, left_value), (right_key, right_value))| {
          left_key == right_key && json_equal_ordered(left_value, right_value)
        })
  } else if let (JsonValue::Array(left), JsonValue::Array(right)) = (left, right) {
    left.len() == right.len()
      && left
        .iter()
        .zip(right)
        .all(|(left, right)| json_equal_ordered(left, right))
  } else {
    left == right
  }
}

#[must_use]
pub fn declarations_equal(left: &Tool, right: &Tool) -> bool {
  left.name == right.name
    && left.description == right.description
    && json_equal_ordered(left.parameters.json(), right.parameters.json())
    && left.constrained_sampling == right.constrained_sampling
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolStateChanges {
  pub tools_added: Vec<Tool>,
  pub tools_removed: Vec<ToolReference>,
}

#[must_use]
pub fn get_tool_state_changes(previous: &[Tool], current: &[Tool]) -> ToolStateChanges {
  let previous_tools: IndexMap<&str, &Tool> = previous
    .iter()
    .map(|tool| (tool.name.as_str(), tool))
    .collect();
  let current_tools: IndexMap<&str, &Tool> = current
    .iter()
    .map(|tool| (tool.name.as_str(), tool))
    .collect();
  ToolStateChanges {
    tools_added: current
      .iter()
      .filter(|tool| {
        previous_tools
          .get(tool.name.as_str())
          .is_none_or(|previous_tool| !declarations_equal(previous_tool, tool))
      })
      .map(to_tool_declaration)
      .collect(),
    tools_removed: previous
      .iter()
      .filter(|tool| {
        current_tools
          .get(tool.name.as_str())
          .is_none_or(|current_tool| !declarations_equal(tool, current_tool))
      })
      .map(|tool| ToolReference {
        name: tool.name.clone(),
      })
      .collect(),
  }
}

#[must_use]
pub fn get_declared_tools<M: TranscriptMessage>(messages: &[M]) -> Vec<Tool> {
  let mut definitions: IndexMap<&str, &Tool> = IndexMap::new();
  for message in messages {
    let Some(message) = message.as_system_message() else {
      continue;
    };
    for tool in message.tools_added.iter().flatten() {
      definitions.insert(&tool.name, tool);
    }
  }
  definitions.into_values().cloned().collect()
}

#[deprecated(
  since = "0.10.100",
  note = "No built-in transport needs this anymore: Anthropic expresses redefinitions with inline \
            `tool_definition` blocks. Kept for API compatibility."
)]
#[must_use]
pub fn has_tool_redefinitions<M: TranscriptMessage>(messages: &[M]) -> bool {
  let mut declared: IndexMap<&str, &Tool> = IndexMap::new();
  for message in messages {
    let Some(message) = message.as_system_message() else {
      continue;
    };
    for tool in message.tools_added.iter().flatten() {
      if declared
        .get(tool.name.as_str())
        .is_some_and(|previous| !declarations_equal(previous, tool))
      {
        return true;
      }
      declared.insert(&tool.name, tool);
    }
  }
  false
}

#[must_use]
pub fn has_non_additive_tool_changes<M: TranscriptMessage>(messages: &[M]) -> bool {
  let mut declared: std::collections::HashSet<&str> = std::collections::HashSet::new();
  for message in messages {
    let Some(message) = message.as_system_message() else {
      continue;
    };
    if message
      .tools_removed
      .as_ref()
      .is_some_and(|removed| !removed.is_empty())
    {
      return true;
    }
    for tool in message.tools_added.iter().flatten() {
      if !declared.insert(&tool.name) {
        return true;
      }
    }
  }
  false
}

#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptTools {
  pub request_tools: Vec<Tool>,
  pub anchors_additions: bool,
}

#[must_use]
pub fn resolve_transcript_tools<M: TranscriptMessage>(
  messages: &[M],
  supports_tool_additions: bool,
) -> TranscriptTools {
  let anchors_additions = supports_tool_additions && !has_non_additive_tool_changes(messages);
  TranscriptTools {
    request_tools: if anchors_additions {
      get_initial_system_message(messages)
        .and_then(|message| message.tools_added.clone())
        .unwrap_or_default()
    } else {
      get_current_tools(messages)
    },
    anchors_additions,
  }
}

#[cfg(test)]
mod tests;
