use super::*;

fn entry(provider: &str, id: &str) -> eukhe_types::ai::CatalogModel {
  serde_json::from_value(serde_json::json!({
      "id": id,
      "name": format!("{provider}/{id}"),
      "api": "openai-completions",
      "provider": provider,
      "baseUrl": "https://example.invalid/v1",
      "reasoning": false,
      "input": ["text"],
      "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0 },
      "contextWindow": 128_000,
      "maxTokens": 4096,
      "thinkingLevels": ["off"],
      "serviceTiers": ["default"],
  }))
  .expect("mock model deserializes")
}

#[test]
fn the_provider_disambiguates_duplicate_ids() {
  let catalog = vec![
    entry("openrouter", "z-ai/glm-5.3"),
    entry("local-inference", "z-ai/glm-5.3"),
  ];
  let resolved = find_current_model_entry(&catalog, Some("local-inference"), "z-ai/glm-5.3");
  assert_eq!(
    resolved.map(|entry| entry.model.provider.as_str()),
    Some("local-inference"),
    "the session's own provider's entry wins, not the first same-id entry"
  );
}

#[test]
fn a_known_provider_never_adopts_another_providers_same_id() {
  let catalog = vec![entry("openrouter", "z-ai/glm-5.3")];
  let resolved = find_current_model_entry(&catalog, Some("local-inference"), "z-ai/glm-5.3");
  assert!(
    resolved.is_none(),
    "a missing own-provider entry must resolve no current model"
  );
}

#[test]
fn a_missing_provider_falls_back_to_the_id() {
  let catalog = vec![
    entry("openrouter", "z-ai/glm-5.3"),
    entry("local-inference", "z-ai/glm-5.3"),
  ];
  let resolved = find_current_model_entry(&catalog, None, "z-ai/glm-5.3");
  assert_eq!(
    resolved.map(|entry| entry.model.provider.as_str()),
    Some("openrouter"),
    "without a provider the id-only fallback keeps resolving the first match"
  );
}
