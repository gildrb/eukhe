use std::collections::BTreeMap;

use super::Rulebook;

pub(super) type ProviderDefaults = BTreeMap<String, String>;

#[must_use]
pub fn provider_default_model(provider: &str) -> Option<&'static str> {
  Rulebook::shipped()
    .provider_defaults
    .get(provider)
    .map(String::as_str)
}

pub fn provider_defaults() -> impl Iterator<Item = (&'static str, &'static str)> {
  Rulebook::shipped()
    .provider_defaults
    .iter()
    .map(|(provider, model)| (provider.as_str(), model.as_str()))
}
