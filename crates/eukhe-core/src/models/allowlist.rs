use eukhe_bend::rules::glob;
use eukhe_bend::{expect_core, Entry};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelAllowlistRefusal {
  pub selector: String,
}

impl std::fmt::Display for ModelAllowlistRefusal {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(
      f,
      "Model \"{}\" is blocked by the daemon model allowlist (settings \"allowedModels\"); \
             the daemon never falls back to a different model. Allow it in the settings \
             or pick an allowed model.",
      self.selector
    )
  }
}

impl std::error::Error for ModelAllowlistRefusal {}

#[must_use]
pub fn model_allowed(selector: &str, allowlist: &[String]) -> bool {
  let patterns: Vec<String> = allowlist
    .iter()
    .map(|pattern| pattern.to_lowercase())
    .collect();
  expect_core(
    Entry::Glob,
    glob::model_allowed(&selector.to_lowercase(), &patterns),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  const SELECTOR: &str = "openrouter/openai/gpt-5.4";

  #[test]
  fn exact_and_bare_id_patterns_match_case_insensitively() {
    assert!(model_allowed(
      SELECTOR,
      &["openrouter/openai/gpt-5.4".to_string()]
    ));
    assert!(model_allowed(
      SELECTOR,
      &["OpenRouter/OpenAI/GPT-5.4".to_string()]
    ));
    assert!(model_allowed(SELECTOR, &["openai/gpt-5.4".to_string()]));
    assert!(!model_allowed(SELECTOR, &["gpt-5.4".to_string()]));
    assert!(!model_allowed(
      SELECTOR,
      &["openrouter/openai/gpt-5.4-mini".to_string()]
    ));
  }

  #[test]
  fn the_refusal_error_carries_the_selector() {
    let refusal = ModelAllowlistRefusal {
      selector: "zai/glm-5.3".to_string(),
    };
    assert_eq!(refusal.selector, "zai/glm-5.3");
    let message = refusal.to_string();
    assert!(
      message.contains("Model \"zai/glm-5.3\" is blocked by the daemon model allowlist"),
      "{message}"
    );
    assert!(message.contains("never falls back"), "{message}");
  }
}
