use std::sync::Arc;

use eukhe_tokens::{MessageParts, ModelRef, Tokenizer};
use eukhe_types::pi_ai::{Message, Model, StopReason, Usage};

use super::js::stringify_tools;
use super::text::system_message_text;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextTokens {
  pub tokens: u64,
  pub usage_tokens: u64,
  pub trailing_tokens: u64,
  pub last_usage_index: Option<usize>,
}

#[must_use]
pub fn model_tokenizer(model: &Model) -> Arc<Tokenizer> {
  Tokenizer::for_model(ModelRef {
    id: &model.id,
    provider: model.provider.as_str(),
    api: model.api.as_str(),
  })
}

#[must_use]
pub fn calculate_context_tokens(usage: &Usage) -> u64 {
  if usage.total_tokens > 0 {
    usage.total_tokens
  } else {
    context_from_components(usage, usage.input > 0)
  }
}

pub(crate) fn context_from_components(usage: &Usage, has_prompt: bool) -> u64 {
  if has_prompt {
    usage.component_tokens()
  } else {
    0
  }
}

fn fragment(value: Option<&Result<String, serde_json::Error>>) -> &str {
  match value {
    Some(Ok(text)) => text,
    Some(Err(_)) => "[unserializable]",
    None => "",
  }
}

#[must_use]
pub fn message_tokens(tokenizer: &Tokenizer, message: &Message) -> u64 {
  let Message::System(system) = message else {
    return MessageParts::from_pi_ai(message).map_or(0, |parts| tokenizer.count_message(&parts));
  };
  let text = system_message_text(system);
  let added = system.tools_added.as_deref().map(stringify_tools);
  let removed = system.tools_removed.as_ref().map(serde_json::to_string);
  tokenizer.count_fragments(&[
    text.as_ref(),
    fragment(added.as_ref()),
    fragment(removed.as_ref()),
  ])
}

fn get_last_assistant_usage_info(
  tokenizer: &Tokenizer,
  messages: &[Message],
) -> Option<(usize, u64)> {
  let mut latest = 0;
  let mut measured = None;
  let mut previous_model = None;
  for (index, message) in messages.iter().enumerate() {
    latest = latest.max(message.timestamp());
    let Some(assistant) = message.as_assistant() else {
      continue;
    };
    let model = (&assistant.api, &assistant.provider, &assistant.model);
    if previous_model
      .replace(model)
      .is_some_and(|previous| previous != model)
    {
      measured = None;
    }
    if assistant.timestamp < latest
      || matches!(
        assistant.stop_reason,
        StopReason::Aborted | StopReason::Error
      )
    {
      continue;
    }
    let tokens = calculate_context_tokens(&assistant.usage);
    if tokens > 0 {
      measured = Some((index, tokens));
    }
  }
  let anchor = measured?;
  let (api, provider, id) = previous_model?;
  let reader = Tokenizer::for_model(ModelRef {
    api: api.as_str(),
    provider: provider.as_str(),
    id,
  });
  std::ptr::eq(tokenizer, reader.as_ref()).then_some(anchor)
}

#[must_use]
pub fn context_tokens(tokenizer: &Tokenizer, messages: &[Message]) -> ContextTokens {
  let (usage_tokens, last_usage_index, trailing) =
    get_last_assistant_usage_info(tokenizer, messages)
      .map_or((0, None, messages), |(index, tokens)| {
        (tokens, Some(index), &messages[index + 1..])
      });
  let trailing_tokens = trailing
    .iter()
    .map(|message| message_tokens(tokenizer, message))
    .fold(0, u64::saturating_add);
  ContextTokens {
    tokens: usage_tokens.saturating_add(trailing_tokens),
    usage_tokens,
    trailing_tokens,
    last_usage_index,
  }
}

const LOCAL_COUNT_MARGIN_DIVISOR: u64 = 10;

const MESSAGE_FRAMING_TOKENS: u64 = 16;

#[must_use]
pub fn output_cap_prompt_tokens(tokenizer: &Tokenizer, messages: &[Message]) -> u64 {
  let counted = context_tokens(tokenizer, messages);
  let local_messages = messages.len() - counted.last_usage_index.map_or(0, |index| index + 1);
  counted
    .tokens
    .saturating_add(counted.trailing_tokens.div_ceil(LOCAL_COUNT_MARGIN_DIVISOR))
    .saturating_add(local_messages as u64 * MESSAGE_FRAMING_TOKENS)
}

#[cfg(test)]
#[path = "context_tokens_tests.rs"]
mod tests;
