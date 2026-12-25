use super::*;

fn pi_model(value: serde_json::Value) -> pi_ai::Model {
  serde_json::from_value(value).expect("a pi-ai model")
}

#[test]
fn every_shared_field_carries_over() {
  let source = pi_model(serde_json::json!({
      "id": "m-1",
      "name": "Model One",
      "api": "openai-completions",
      "provider": "prov",
      "baseUrl": "https://prov.example/v1",
      "reasoning": true,
      "thinkingLevelMap": {"off": null, "high": "high", "minimal": "low"},
      "input": ["text", "image"],
      "cost": {
          "input": 1.25,
          "output": 10,
          "cacheRead": 0.125,
          "cacheWrite": 0,
          "tiers": [{"input": 2.5, "output": 15, "cacheRead": 0.25, "cacheWrite": 0, "inputTokensAbove": 200_000}]
      },
      "contextWindow": 400_000,
      "maxTokens": 128_000,
      "featured": true,
      "headers": {"X-Title": "eukhe", "A-First": "1"},
      "compat": {"supportsDeveloperRole": false, "maxTokensField": "max_tokens"},
      "promptCache": {"short": 300}
  }));
  let converted = registry_model(&source).expect("converts");
  let expected: Model = serde_json::from_value(serde_json::json!({
      "id": "m-1",
      "name": "Model One",
      "api": "openai-completions",
      "provider": "prov",
      "baseUrl": "https://prov.example/v1",
      "reasoning": true,
      "thinkingLevelMap": {"off": null, "minimal": "low", "high": "high"},
      "input": ["text", "image"],
      "cost": {"input": 1.25, "output": 10, "cacheRead": 0.125, "cacheWrite": 0},
      "contextWindow": 400_000,
      "maxTokens": 128_000,
      "featured": true,
      "headers": {"A-First": "1", "X-Title": "eukhe"},
      "compat": {"supportsDeveloperRole": false, "maxTokensField": "max_tokens"}
  }))
  .expect("a registry model");
  assert_eq!(converted, expected);
  assert!(!converted.max_tokens_explicit);
}

#[test]
fn absent_optional_fields_stay_absent() {
  let source = pi_model(serde_json::json!({
      "id": "bare",
      "name": "Bare",
      "api": "anthropic-messages",
      "provider": "anthropic",
      "baseUrl": "https://api.anthropic.com",
      "reasoning": false,
      "input": ["text"],
      "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0},
      "contextWindow": 1,
      "maxTokens": 1
  }));
  let converted = registry_model(&source).expect("converts");
  assert_eq!(converted.thinking_level_map, None);
  assert_eq!(converted.headers, None);
  assert_eq!(converted.compat, None);
  assert_eq!(converted.featured, None);
  assert_eq!(converted.input, vec![pi_ai::Modality::Text]);
}
