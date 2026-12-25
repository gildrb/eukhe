use super::*;

const SELECTOR: &str = "openrouter/openai/gpt-5.4";

#[test]
fn exact_and_bare_id_patterns_match_case_insensitively() {
  // Full selector, exact.
  assert!(model_allowed(
    SELECTOR,
    &["openrouter/openai/gpt-5.4".to_string()]
  ));
  // Case folds both sides.
  assert!(model_allowed(
    SELECTOR,
    &["OpenRouter/OpenAI/GPT-5.4".to_string()]
  ));
  // The bare id (openrouter ids carry slashes) matches without the
  // provider.
  assert!(model_allowed(SELECTOR, &["openai/gpt-5.4".to_string()]));
  assert!(!model_allowed(SELECTOR, &["gpt-5.4".to_string()]));
  // A different model does not.
  assert!(!model_allowed(
    SELECTOR,
    &["openrouter/openai/gpt-5.4-mini".to_string()]
  ));
}
