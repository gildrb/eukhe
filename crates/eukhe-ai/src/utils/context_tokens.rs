use std::sync::Arc;

use eukhe_tokens::{MessageParts, ModelRef, Tokenizer};
use eukhe_types::pi_ai::{Message, Model, StopReason, Usage};

use super::js::json_stringify;
use super::text::get_system_message_text;

/// The context size of a transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextTokens {
  /// Total context tokens.
  pub tokens: u64,
  /// Tokens reported by the most recent applicable assistant usage block.
  pub usage_tokens: u64,
  /// Counted tokens of the messages after that usage block.
  pub trailing_tokens: u64,
  /// Index of the applicable message that provided usage, if any.
  pub last_usage_index: Option<usize>,
}

/// The shared tokenizer of the model a request goes to.
#[must_use]
pub fn model_tokenizer(model: &Model) -> Arc<Tokenizer> {
  Tokenizer::for_model(ModelRef {
    id: &model.id,
    provider: model.provider.as_str(),
    api: model.api.as_str(),
  })
}

/// Context tokens a usage block describes: `total_tokens`, or the sum of its parts when zero.
#[must_use]
pub fn calculate_context_tokens(usage: &Usage) -> u64 {
  if usage.total_tokens == 0 {
    usage.component_tokens()
  } else {
    usage.total_tokens
  }
}

/// `JSON.stringify(value)` of a serializable value.
fn stringify<T: serde::Serialize>(value: &T) -> String {
  // Transcript types always serialize (string keys, finite numbers); the
  // TS fallback for unserializable values is `[unserializable]`.
  serde_json::to_value(value).map_or_else(
    |_| "[unserializable]".to_owned(),
    |value| json_stringify(&value),
  )
}

/// Tokens one message adds to a request under `tokenizer`: a system
/// message its prompt text and the tool declarations it adds or removes.
#[must_use]
pub fn message_tokens(tokenizer: &Tokenizer, message: &Message) -> u64 {
  let Message::System(system) = message else {
    return MessageParts::from_pi_ai(message).map_or(0, |parts| tokenizer.count_message(&parts));
  };
  let mut fragments = vec![get_system_message_text(system)];
  fragments.extend(
    [
      system.tools_added.as_ref().map(stringify),
      system.tools_removed.as_ref().map(stringify),
    ]
    .into_iter()
    .flatten(),
  );
  tokenizer.count_fragments(&fragments)
}

/// The last assistant usage that still describes the transcript prefix.
fn get_last_assistant_usage_info(messages: &[Message]) -> Option<(usize, u64)> {
  let mut latest = 0;
  let mut measured = None;
  for (index, message) in messages.iter().enumerate() {
    // A newer prefix (e.g. an inserted summary) invalidates an older response.
    latest = latest.max(message.timestamp());
    let Some(assistant) = message.as_assistant() else {
      continue;
    };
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
  measured
}

/// The context size of a transcript (pass `TranscriptContext::messages()`
/// for a normalized context): the last applicable assistant usage plus the
/// counted tokens of the messages after it, or of every message.
#[must_use]
pub fn context_tokens(tokenizer: &Tokenizer, messages: &[Message]) -> ContextTokens {
  let (usage_tokens, last_usage_index, trailing) = get_last_assistant_usage_info(messages)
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

/// Locally counted prompt tokens are padded by 1/this before the output
/// cap is sized: the provider's tokenizer can disagree with the local one
/// by a few percent.
const LOCAL_COUNT_MARGIN_DIVISOR: u64 = 10;

/// Chat-template framing charged per locally counted message: a count is
/// message content, and every template wraps a message in role markers and
/// separators.
const MESSAGE_FRAMING_TOKENS: u64 = 16;

/// The prompt of a request as the output cap sizes it: the provider's
/// count at the last applicable assistant usage, exact, plus the local
/// count of the messages after it (of every message without one), padded
/// by a tenth and [`MESSAGE_FRAMING_TOKENS`] per message.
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
