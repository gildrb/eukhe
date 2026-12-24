use std::collections::BTreeMap;

use super::Rulebook;

/// The `provider_defaults` table: one model id per provider id.
pub(super) type ProviderDefaults = BTreeMap<String, String>;

/// The default model id of `provider` in the shipped rulebook; `None` when
/// the table does not name the provider.
#[must_use]
pub fn provider_default_model(provider: &str) -> Option<&'static str> {
  Rulebook::shipped()
    .provider_defaults
    .get(provider)
    .map(String::as_str)
}

/// Every `(provider id, model id)` pair of the shipped table, in provider
/// id order.
pub fn provider_defaults() -> impl Iterator<Item = (&'static str, &'static str)> {
  Rulebook::shipped()
    .provider_defaults
    .iter()
    .map(|(provider, model)| (provider.as_str(), model.as_str()))
}
