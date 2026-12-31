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

/// New text after the last usage counts with the model's tokenizer
/// (`o200k_base` for a model the catalog names no tokenizer for).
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

/// The output cap's prompt keeps the provider's count exact and pads
/// only the locally counted tail: a tenth of its tokens, rounded up,
/// and 16 framing tokens per message.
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

#[test]
fn system_tools_match_js_wire_fragments() -> Result<(), serde_json::Error> {
  let system: eukhe_types::pi_ai::SystemMessage = serde_json::from_value(serde_json::json!({
    "role": "system",
    "timestamp": 1,
    "content": "Core",
    "sections": {"gone": null, "empty": "", "current": "例"},
    "toolsAdded": [
      {
        "name": "a\"\\",
        "description": "λ\n\u{0001}",
        "parameters": {"x": null, "10": true, "2": false, "01": ["null", 1.0, 1e-8]},
        "constrainedSampling": false,
        "priority": 2
      },
      {"name": "b", "description": "", "parameters": null}
    ],
    "toolsRemoved": [{"name": "old\t\"例"}]
  }))?;
  let tools = system.tools_added.as_deref().unwrap_or_default();
  let added = super::super::js::json_stringify(&serde_json::to_value(tools)?);
  let removed = super::super::js::json_stringify(&serde_json::to_value(&system.tools_removed)?);
  assert_eq!(stringify_tools(tools)?, added);
  assert_eq!(
    message_tokens(&Tokenizer::for_model(MODEL), &Message::System(system)),
    o200k("Core\n\n例") + o200k(&added) + o200k(&removed)
  );
  Ok(())
}
