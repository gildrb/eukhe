use eukhe_types::ai::ServiceTier::{Auto, Default, Flex, Priority, Scale};

use super::{service_tiers, supports_service_tier};
use crate::quirks::ModelKey;

fn key<'a>(provider: &'a str, api: &'a str, id: &'a str) -> ModelKey<'a> {
  ModelKey {
    id,
    name: id,
    api,
    provider,
    base_url: "https://example.invalid/v1",
  }
}

#[test]
fn a_priority_family_does_not_grant_flex_on_the_codex_backend() {
  let codex = key("openai-codex", "openai-codex-responses", "gpt-5.6-mini");
  assert!(supports_service_tier(codex, Priority));
  assert!(!supports_service_tier(codex, Flex));
  assert!(supports_service_tier(
    key("openai", "openai-responses", codex.id),
    Flex
  ));
}

/// The tiers of each kind of entry: provider and API; provider, API
/// and family (flex only on the API-key backend); no entry.
#[test]
fn a_model_honors_the_tiers_of_its_provider_api_and_family() {
  assert_eq!(
    [
      key("openai", "openai-responses", "gpt-5.5"),
      key("openai", "openai-responses", "gpt-5.1"),
      key("openai-codex", "openai-codex-responses", "gpt-5.6-mini"),
      key("openai-codex", "openai-codex-responses", "gpt-6-astra"),
      key("openrouter", "openai-completions", "openai/qwen-4.9"),
      key(
        "openrouter",
        "anthropic-messages",
        "anthropic/claude-fable-5"
      ),
      key("openai", "openai-completions", "gpt-5.5"),
      key("local", "openai-completions", "qwen3.8-27b"),
    ]
    .map(service_tiers),
    [
      vec![Auto, Default, Flex, Scale, Priority],
      vec![Auto, Default, Scale],
      vec![Auto, Default, Scale, Priority],
      vec![Auto, Default, Scale, Priority],
      vec![Default, Flex, Priority],
      vec![Default],
      vec![Default],
      vec![Default],
    ]
  );
}
