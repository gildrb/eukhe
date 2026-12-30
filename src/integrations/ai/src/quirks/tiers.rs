use eukhe_types::ai::ServiceTier;
use serde::Deserialize;

use super::{shipped_family, ModelKey, Rulebook};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TierEntry {
  provider: String,
  api: String,
  pub(super) family: Option<String>,
  tiers: Vec<ServiceTier>,
}

fn supported(model: ModelKey<'_>) -> [bool; ServiceTier::ALL.len()] {
  let family = std::cell::LazyCell::new(|| shipped_family(model.id, model.name));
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
          .is_none_or(|target| Some(target) == *family)
    })
    .flat_map(|entry| &entry.tiers)
    .for_each(|tier| {
      supported[*tier as usize] = true;
    });
  supported
}

#[must_use]
pub fn service_tiers(model: ModelKey<'_>) -> Vec<ServiceTier> {
  let supported = supported(model);
  ServiceTier::ALL
    .iter()
    .copied()
    .filter(|tier| supported[*tier as usize])
    .collect()
}

#[must_use]
pub fn supports_service_tier(model: ModelKey<'_>, tier: ServiceTier) -> bool {
  supported(model)[tier as usize]
}

#[cfg(test)]
#[path = "tiers_tests.rs"]
mod tests;
