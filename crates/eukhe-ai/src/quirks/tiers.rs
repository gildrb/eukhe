use eukhe_types::ai::ServiceTier;
use serde::Deserialize;

use super::{shipped_family, ModelKey, Rulebook};

/// One entry of the table: the tiers that `provider` honors over the wire
/// API `api`, for every model, or only for the models of `family`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TierEntry {
  provider: String,
  api: String,
  pub(super) family: Option<String>,
  tiers: Vec<ServiceTier>,
}

fn supported(model: ModelKey<'_>) -> [bool; ServiceTier::ALL.len()] {
  let family = shipped_family(model.id, model.name);
  let mut supported = [false; ServiceTier::ALL.len()];
  supported[ServiceTier::Default as usize] = true;
  Rulebook::shipped()
    .service_tiers
    .iter()
    .filter(|entry| {
      entry.provider == model.provider
        && entry.api == model.api
        && entry
          .family
          .as_deref()
          .is_none_or(|target| Some(target) == family)
    })
    .flat_map(|entry| &entry.tiers)
    .for_each(|tier| {
      supported[*tier as usize] = true;
    });
  supported
}

/// The service tiers that the provider of `model` honors, in
/// [`ServiceTier::ALL`] order: `default` always, and each tier of each
/// entry of the shipped table whose provider and wire API are the model's
/// and whose family, when the entry names one, is the model's family. A
/// model that two families match names no family (the overlap is logged).
#[must_use]
pub fn service_tiers(model: ModelKey<'_>) -> Vec<ServiceTier> {
  let supported = supported(model);
  ServiceTier::ALL
    .iter()
    .copied()
    .filter(|tier| supported[*tier as usize])
    .collect()
}

/// Whether the provider of `model` honors `tier` ([`service_tiers`]).
#[must_use]
pub fn supports_service_tier(model: ModelKey<'_>, tier: ServiceTier) -> bool {
  supported(model)[tier as usize]
}

#[cfg(test)]
#[path = "tiers_tests.rs"]
mod tests;
