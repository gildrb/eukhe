use serde_json::json;

use super::*;

/// Text-only model so the image downgrade path runs (the primary crash
/// site for null tool result content).
fn make_text_only_model() -> Model {
  serde_json::from_value(json!({
      "id": "test-model",
      "name": "Test Model",
      "api": "openai-completions",
      "provider": "openai",
      "baseUrl": "https://example.invalid/v1",
      "reasoning": false,
      "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 128_000,
      "maxTokens": 16000,
  }))
  .expect("model")
}

/// Port of `lax-message-content.test.ts` (the transform half; lax
/// deserialization itself is tested in `eukhe_types::pi_ai`).
#[test]
fn normalizes_null_missing_content_to_an_empty_array_instead_of_crashing() {
  let messages: Vec<Message> = serde_json::from_value(json!([
      { "role": "user", "content": null, "timestamp": 1 },
      {
          "role": "assistant",
          "content": null,
          "api": "openai-completions",
          "provider": "openai",
          "model": "test-model",
          "usage": {
              "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
              "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
          },
          "stopReason": "stop",
          "timestamp": 1,
      },
      {
          "role": "toolResult",
          "toolCallId": "call_1",
          "toolName": "web_search",
          "isError": false,
          "timestamp": 1,
      },
  ]))
  .expect("messages");

  let result = transform_messages(&messages, &make_text_only_model(), None);

  assert_eq!(result.len(), 3);
  for message in &result {
    assert_eq!(
      serde_json::to_value(message).expect("message")["content"],
      json!([])
    );
  }
}
