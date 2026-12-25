use std::collections::HashSet;

use eukhe_bend::rules::model_facts::{tier_row, TierRow};
use eukhe_bend::rules::model_name::{self, NameRule};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

use super::name_rules::{self, NameRuleEntry};
use super::{ModelKey, Rulebook};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TierPriceRow {
  provider: String,
  api: String,
  model: Option<String>,
  tiers: Vec<String>,
  multiplier: f64,
}

#[derive(Debug, Default)]
pub(super) struct TierPrices(Vec<TierPriceRow>);

impl<'de> Deserialize<'de> for TierPrices {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let rows = Vec::<TierPriceRow>::deserialize(deserializer)?;
    let mut priced = HashSet::new();
    for row in &rows {
      if !row.multiplier.is_finite() || row.multiplier < 0.0 {
        return Err(D::Error::custom(format!(
          "service_tier_prices: the multiplier {} of {}/{} is not a price",
          row.multiplier, row.provider, row.api
        )));
      }
      for tier in &row.tiers {
        if !priced.insert((&row.provider, &row.api, &row.model, tier)) {
          return Err(D::Error::custom(format!(
            "service_tier_prices: two rows price tier `{tier}` of {}/{} (model {:?})",
            row.provider, row.api, row.model
          )));
        }
      }
    }
    Ok(Self(rows))
  }
}

#[must_use]
pub fn service_tier_multiplier(model: ModelKey<'_>, tier: &str) -> Option<f64> {
  let rows: Vec<&TierPriceRow> = Rulebook::shipped()
    .service_tier_prices
    .0
    .iter()
    .filter(|row| row.provider == model.provider)
    .filter(|row| row.api == model.api)
    .collect();
  let facts: Vec<TierRow> = rows
    .iter()
    .map(|row| TierRow {
      model: row.model.as_ref().map(|id| id == model.id),
      tier: row.tiers.iter().any(|priced| priced == tier),
    })
    .collect();
  tier_row(&facts).map(|index| rows[index].multiplier)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LongWriteEntry {
  #[serde(rename = "match")]
  rules: Vec<NameRuleEntry>,
  input_multiplier: f64,
}

#[derive(Debug)]
struct LongWriteRow {
  rules: Vec<NameRule>,
  input_multiplier: f64,
}

#[derive(Debug, Default)]
pub(super) struct LongWritePrices(Vec<LongWriteRow>);

impl<'de> Deserialize<'de> for LongWritePrices {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    Vec::<LongWriteEntry>::deserialize(deserializer)?
      .into_iter()
      .enumerate()
      .map(|(row, entry)| {
        if !entry.input_multiplier.is_finite() || entry.input_multiplier < 0.0 {
          return Err(D::Error::custom(format!(
            "cache_write_1h_prices: the multiplier {} of row {row} is not a price",
            entry.input_multiplier
          )));
        }
        name_rules::rules(entry.rules)
          .map(|rules| LongWriteRow {
            rules,
            input_multiplier: entry.input_multiplier,
          })
          .map_err(|reason| D::Error::custom(format!("cache_write_1h_prices: row {row}: {reason}")))
      })
      .collect::<Result<_, _>>()
      .map(Self)
  }
}

#[must_use]
pub fn cache_write_1h_multiplier(model_id: &str) -> Option<f64> {
  let rows = &Rulebook::shipped().cache_write_1h_prices.0;
  let sets: Vec<&[NameRule]> = rows.iter().map(|row| row.rules.as_slice()).collect();
  let lower_id = [model_id.to_lowercase()];
  let verdicts = model_name::holds(&sets, &[&lower_id]);
  rows
    .iter()
    .zip(verdicts)
    .find(|(_, holds)| *holds)
    .map(|(row, _)| row.input_multiplier)
}

#[cfg(test)]
mod tests;
