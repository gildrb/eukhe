use std::collections::{HashMap, HashSet};

use eukhe_types::pi_ai::{
  AssistantContentBlock, AssistantMessage, ImageContent, Message, Modality, Model, StopReason,
  TextContent, ToolResultMessage, UserContent, UserContentBlock, UserMessage,
};

const NON_VISION_USER_IMAGE_PLACEHOLDER: &str = "(image omitted: model does not support images)";
const NON_VISION_TOOL_IMAGE_PLACEHOLDER: &str =
  "(tool image omitted: model does not support images)";

pub type NormalizeToolCallId<'a> = &'a dyn Fn(&str, &Model, &AssistantMessage) -> String;
pub(crate) fn normalize_tool_call_id(id: &str) -> String {
  let mut sanitized = String::with_capacity(id.len().min(64));
  for unit in id.encode_utf16().take(64) {
    let character = u8::try_from(unit)
      .ok()
      .filter(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
      .map_or('_', char::from);
    sanitized.push(character);
  }
  sanitized
}

pub(super) fn images(content: &[UserContentBlock]) -> impl Iterator<Item = &ImageContent> {
  content.iter().filter_map(|block| match block {
    UserContentBlock::Image(image) => Some(image),
    UserContentBlock::Text(_) => None,
  })
}

fn replace_images_with_placeholder(
  content: &[UserContentBlock],
  placeholder: &str,
) -> Vec<UserContentBlock> {
  let mut result = Vec::with_capacity(content.len());
  let mut previous_was_placeholder = false;
  for block in content {
    match block {
      UserContentBlock::Image(_) => {
        if !previous_was_placeholder {
          result.push(UserContentBlock::Text(TextContent::new(placeholder)));
        }
        previous_was_placeholder = true;
      }
      UserContentBlock::Text(text) => {
        previous_was_placeholder = &*text.text == placeholder;
        result.push(block.clone());
      }
    }
  }
  result
}

fn transform_assistant(
  assistant: &AssistantMessage,
  model: &Model,
  normalize_tool_call_id: Option<NormalizeToolCallId<'_>>,
  tool_call_id_map: &mut HashMap<String, String>,
) -> AssistantMessage {
  let is_same_model = assistant.provider == model.provider
    && assistant.api == model.api
    && assistant.model.as_ref() == model.id.as_ref();

  let mut transformed = assistant.clone();
  transformed.content.retain_mut(|block| {
    match block {
      AssistantContentBlock::Thinking(thinking) => {
        if thinking.redacted == Some(true) {
          return is_same_model;
        }
        if is_same_model
          && thinking
            .thinking_signature
            .as_deref()
            .is_some_and(|s| !s.is_empty())
        {
          return true;
        }
        if crate::utils::js::js_trim(&thinking.thinking).is_empty() {
          return false;
        }
        if !is_same_model {
          *block = AssistantContentBlock::Text(TextContent::new(std::sync::Arc::clone(
            &thinking.thinking,
          )));
        }
      }
      AssistantContentBlock::Text(text) => {
        if !is_same_model {
          text.text_signature = None;
          text.cache_breakpoint = None;
        }
      }
      AssistantContentBlock::ToolCall(tool_call) => {
        if !is_same_model {
          tool_call.thought_signature = tool_call.thought_signature.take().filter(String::is_empty);
          if let Some(normalize) = normalize_tool_call_id {
            let normalized_id = normalize(&tool_call.id, model, assistant);
            if normalized_id != tool_call.id {
              tool_call_id_map.insert(tool_call.id.clone(), normalized_id.clone());
              tool_call.id = normalized_id;
            }
          }
        }
      }
    }
    true
  });
  transformed
}

#[must_use]
pub fn transform_messages(
  messages: &[Message],
  model: &Model,
  normalize_tool_call_id: Option<NormalizeToolCallId<'_>>,
) -> Vec<Message> {
  let mut tool_call_id_map: HashMap<String, String> = HashMap::new();
  let supports_images = model.input.contains(&Modality::Image);

  let mut pass = TransformOutput {
    result: Vec::with_capacity(messages.len()),
    ..TransformOutput::default()
  };
  for message in messages {
    match message {
      Message::User(user) => {
        pass.close_pending_tool_calls();
        let content = match &user.content {
          UserContent::Blocks(blocks) if !supports_images => UserContent::Blocks(
            replace_images_with_placeholder(blocks, NON_VISION_USER_IMAGE_PLACEHOLDER),
          ),
          content => content.clone(),
        };
        pass.result.push(Message::User(UserMessage {
          content,
          timestamp: user.timestamp,
        }));
      }
      Message::ToolResult(source) => {
        let mut result = source.clone();
        if !supports_images {
          result.content =
            replace_images_with_placeholder(&source.content, NON_VISION_TOOL_IMAGE_PLACEHOLDER);
        }
        if let Some(normalized) = tool_call_id_map
          .get(&source.tool_call_id)
          .filter(|id| !id.is_empty())
        {
          result.tool_call_id.clone_from(normalized);
        }
        pass
          .existing_tool_result_ids
          .insert(result.tool_call_id.clone());
        pass.result.push(Message::ToolResult(result));
      }
      Message::Assistant(assistant) => {
        let assistant = transform_assistant(
          assistant,
          model,
          normalize_tool_call_id,
          &mut tool_call_id_map,
        );
        pass.close_pending_tool_calls();
        if matches!(
          assistant.stop_reason,
          StopReason::Error | StopReason::Aborted
        ) {
          continue;
        }
        pass.pending_tool_calls.extend(
          assistant
            .tool_calls()
            .map(|call| (call.id.clone(), call.name.clone())),
        );
        pass.result.push(Message::Assistant(assistant));
      }
      Message::System(_) => {
        if pass.pending_tool_calls.is_empty() {
          pass.result.push(message.clone());
        } else {
          pass.held_system_messages.push(message.clone());
        }
      }
    }
  }
  pass.close_pending_tool_calls();
  pass.finish()
}

#[derive(Default)]
struct TransformOutput {
  result: Vec<Message>,
  pending_tool_calls: Vec<(String, String)>,
  existing_tool_result_ids: HashSet<String>,
  held_system_messages: Vec<Message>,
  missing_results: Vec<(usize, String, String)>,
}

impl TransformOutput {
  fn close_pending_tool_calls(&mut self) {
    let position = self.result.len();
    self.missing_results.extend(
      self
        .pending_tool_calls
        .drain(..)
        .filter(|(id, _)| !self.existing_tool_result_ids.contains(id))
        .map(|(id, name)| (position, id, name)),
    );
    self.existing_tool_result_ids.clear();
    self.result.append(&mut self.held_system_messages);
  }

  // Sample synthetic timestamps only after every normalization callback has run,
  // including those on discarded assistants. Complete histories need no merge.
  fn finish(self) -> Vec<Message> {
    if self.missing_results.is_empty() {
      return self.result;
    }
    let mut output = Vec::with_capacity(self.result.len() + self.missing_results.len());
    let mut messages = self.result.into_iter();
    let mut consumed = 0;
    for (position, id, name) in self.missing_results {
      output.extend(messages.by_ref().take(position - consumed));
      consumed = position;
      output.push(Message::ToolResult(ToolResultMessage {
        tool_call_id: id,
        tool_name: name,
        content: vec![UserContentBlock::Text(TextContent::new(
          "No result provided",
        ))],
        details: None,
        usage: None,
        nested_calls: None,
        is_error: true,
        timestamp: crate::utils::now_ms(),
        duration_ms: None,
      }));
    }
    output.extend(messages);
    output
  }
}

#[cfg(test)]
#[path = "transform_messages_tests.rs"]
mod tests;
