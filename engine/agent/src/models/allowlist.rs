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
#[path = "allowlist_tests.rs"]
mod tests;
