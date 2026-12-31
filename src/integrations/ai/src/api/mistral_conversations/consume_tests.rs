use super::*;
use serde_json::json;

#[test]
fn cached_tokens_follow_the_alias_chain() {
  let JsonValue::Object(usage) = json!({
      "prompt_tokens_details": { "cached_tokens": null },
      "num_cached_tokens": 5,
  }) else {
    unreachable!()
  };
  assert!((get_mistral_cached_prompt_tokens(&usage, 4.0) - 4.0).abs() < f64::EPSILON);
}

#[test]
fn stop_reasons() {
  assert!(matches!(
    map_chat_stop_reason("model_length"),
    (StopReason::Length, None)
  ));
  assert_eq!(
    map_chat_stop_reason("x").1.as_deref(),
    Some("Provider stopped with: x")
  );
}

#[test]
fn interrupted_content_keeps_live_text_across_thinking_and_tool_boundaries() {
  use eukhe_types::pi_ai::{Api, ProviderId};

  let mut output = crate::api::empty_message(
    Api::parse("mistral-conversations"),
    ProviderId::parse("mistral"),
    "model".into(),
    StopReason::Pending,
    0,
  );
  let stream = AssistantMessageEventStream::new();
  let mut state = ChatStreamState::new(&mut output, &stream);
  let live = state.writer.partial();
  state.append_thinking("first".into());
  let prefix = live.snapshot();
  state.append_thinking(" second".into());
  state.append_text("answer".into());
  assert!(state
    .apply_tool_call(&json!({"index": 0, "function": {"name": "lookup", "arguments": "{}"}}))
    .is_ok());
  assert!(state
    .apply_content(&json!(["after", "", " tool", null]))
    .is_err());
  drop(state);

  assert!(matches!(
    prefix.content.as_slice(),
    [AssistantContentBlock::Thinking(block)] if &*block.thinking == "first"
  ));
  assert!(matches!(
    output.content.as_slice(),
    [
      AssistantContentBlock::Thinking(thinking),
      AssistantContentBlock::Text(before),
      AssistantContentBlock::ToolCall(call),
      AssistantContentBlock::Text(after),
    ] if &*thinking.thinking == "first second" && &*before.text == "answer"
      && call.name == "lookup" && &*after.text == "after tool"
  ));
  assert_eq!(live.snapshot(), output);
}
