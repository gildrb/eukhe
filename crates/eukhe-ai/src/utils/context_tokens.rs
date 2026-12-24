use std::sync::Arc;

use eukhe_tokens::{MessageParts, ModelRef, Tokenizer};
use eukhe_types::pi_ai::{Message, Model, StopReason, Usage};

use super::js::json_stringify;
use super::text::get_system_message_text;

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
  if usage.total_tokens == 0 {
    usage.component_tokens()
  } else {
    usage.total_tokens
  }
}

fn stringify<T: serde::Serialize>(value: &T) -> String {
  serde_json::to_value(value).map_or_else(
    |_| "[unserializable]".to_owned(),
    |value| json_stringify(&value),
  )
}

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

fn get_last_assistant_usage_info(messages: &[Message]) -> Option<(usize, u64)> {
  let mut latest = 0;
  let mut measured = None;
  for (index, message) in messages.iter().enumerate() {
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
mod tests {
  use eukhe_tokens::Encoding;
  use eukhe_types::pi_ai::{
    AssistantContentBlock, AssistantMessage, Context, TextContent, UserContent, UserMessage,
  };

  use super::*;
  use crate::utils::transcript::normalize_context;

  const MODEL: ModelRef<'static> = ModelRef {
    id: "test-model",
    provider: "openai",
    api: "openai-responses",
  };

  fn create_usage(total_tokens: u64) -> Usage {
    Usage {
      input: total_tokens,
      total_tokens,
      ..Usage::default()
    }
  }

  fn create_assistant(timestamp: u64, total_tokens: u64) -> Message {
    Message::Assistant(AssistantMessage {
      content: vec![AssistantContentBlock::Text(TextContent::new("kept"))],
      api: MODEL.api.into(),
      provider: MODEL.provider.into(),
      model: MODEL.id.into(),
      response_model: None,
      response_id: None,
      provider_thinking_level: None,
      thinking_level: None,
      diagnostics: None,
      usage: create_usage(total_tokens),
      stop_reason: StopReason::Stop,
      deferred: None,
      error_message: None,
      raw_stop_reason: None,
      end_turn: None,
      timestamp,
      duration_ms: None,
      timing: None,
    })
  }

  fn user(text: &str, timestamp: u64) -> Message {
    Message::User(UserMessage {
      content: UserContent::Text(text.into()),
      timestamp,
    })
  }

  fn o200k(text: &str) -> u64 {
    u64::from(Encoding::O200kBase.count(text))
  }

  #[test]
  fn usage_total_tokens_is_authoritative_and_fallback_saturates() {
    let usage = Usage {
      input: u64::MAX,
      output: 1,
      total_tokens: 7,
      ..Usage::default()
    };
    assert_eq!(calculate_context_tokens(&usage), 7);
    assert_eq!(
      calculate_context_tokens(&Usage {
        total_tokens: 0,
        ..usage
      }),
      u64::MAX
    );
  }

  #[test]
  fn context_and_output_cap_saturate_at_u64_max() {
    let tokenizer = Tokenizer::for_model(MODEL);
    let messages = [create_assistant(1, u64::MAX), user("tail", 2)];
    assert_eq!(
      context_tokens(&tokenizer, &messages),
      ContextTokens {
        tokens: u64::MAX,
        usage_tokens: u64::MAX,
        trailing_tokens: o200k("tail"),
        last_usage_index: Some(0),
      }
    );
    assert_eq!(output_cap_prompt_tokens(&tokenizer, &messages), u64::MAX);
  }

  #[test]
  fn counts_new_text_after_the_last_usage() {
    let tail = "The quick brown fox jumps over the lazy dog. ".repeat(80);
    let context = normalize_context(Context {
      system_prompt: None,
      messages: vec![create_assistant(100, 2_000), user(&tail, 200)],
      tools: None,
    });
    assert_eq!(
      context_tokens(&Tokenizer::for_model(MODEL), context.messages()),
      ContextTokens {
        tokens: 2_000 + o200k(&tail),
        usage_tokens: 2_000,
        trailing_tokens: o200k(&tail),
        last_usage_index: Some(0),
      }
    );
  }

  #[test]
  fn ignores_stale_assistant_usage_after_a_newer_message_is_inserted_before_it() {
    let tail = "x".repeat(4_000);
    let context = normalize_context(Context {
      system_prompt: Some("system".into()),
      messages: vec![
        user("summary", 200),
        create_assistant(100, 9_500),
        user(&tail, 300),
      ],
      tools: None,
    });
    let counted = o200k("system") + o200k("summary") + o200k("kept") + o200k(&tail);
    assert_eq!(
      context_tokens(&Tokenizer::for_model(MODEL), context.messages()),
      ContextTokens {
        tokens: counted,
        usage_tokens: 0,
        trailing_tokens: counted,
        last_usage_index: None,
      }
    );
  }

  #[test]
  fn uses_assistant_usage_again_after_a_response_to_the_inserted_context() {
    let context = normalize_context(Context {
      system_prompt: None,
      messages: vec![
        user("summary", 200),
        create_assistant(100, 9_500),
        user("new prompt", 300),
        create_assistant(400, 2_000),
        user("tail", 500),
      ],
      tools: None,
    });
    assert_eq!(
      context_tokens(&Tokenizer::for_model(MODEL), context.messages()),
      ContextTokens {
        tokens: 2_000 + o200k("tail"),
        usage_tokens: 2_000,
        trailing_tokens: o200k("tail"),
        last_usage_index: Some(3),
      }
    );
  }

  #[test]
  fn the_output_cap_prompt_pads_only_the_locally_counted_messages() {
    let tail = " x".repeat(1_005);
    assert_eq!(o200k(&tail), 1_005);
    let tokenizer = Tokenizer::for_model(MODEL);
    let anchored = normalize_context(Context {
      system_prompt: None,
      messages: vec![
        user("first", 100),
        create_assistant(200, 2_000),
        user(&tail, 300),
        user(&tail, 400),
      ],
      tools: None,
    });
    assert_eq!(
      output_cap_prompt_tokens(&tokenizer, anchored.messages()),
      2_000 + 2_010 + 201 + 2 * 16
    );
    let unanchored = normalize_context(Context {
      system_prompt: None,
      messages: vec![user(&tail, 100)],
      tools: None,
    });
    assert_eq!(
      output_cap_prompt_tokens(&tokenizer, unanchored.messages()),
      1_005 + 101 + 16
    );
  }
}
