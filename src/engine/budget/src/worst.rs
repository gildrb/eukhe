use eukhe_types::budget::{BudgetAmounts, BUDGET_AMOUNT_MAX};
use eukhe_types::pi_ai::{ModelCost, ModelCostRates, Usage};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RequestBound {
  pub input_tokens: u64,
  pub billed_input_tokens: u64,
  pub output_cap: u64,
  pub price_multiplier: f64,
  pub cache_write_1h_multiplier: Option<f64>,
}

#[must_use]
#[allow(
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)]
pub fn micros_ceil(dollars: f64) -> u64 {
  ((dollars * 1_000_000.0).ceil() as u64).min(BUDGET_AMOUNT_MAX)
}

#[must_use]
#[allow(clippy::cast_precision_loss)] // Token counts are far below 2^53.
pub fn worst_case_cost_micros(cost: &ModelCost, bound: RequestBound) -> u64 {
  let input_rate = |rates: ModelCostRates| {
    let long_write = bound
      .cache_write_1h_multiplier
      .map_or(rates.cache_write, |multiplier| rates.input * multiplier);
    rates
      .input
      .max(rates.cache_read)
      .max(rates.cache_write)
      .max(long_write)
  };
  let (input, output) = cost
    .tiers
    .iter()
    .flatten()
    .filter(|tier| bound.billed_input_tokens > tier.input_tokens_above)
    .fold(
      (input_rate(cost.rates()), cost.output),
      |(input, output), tier| (input.max(input_rate(tier.rates())), output.max(tier.output)),
    );
  let multiplier = bound.price_multiplier.max(1.0);
  let dollars = (input * bound.input_tokens as f64 + output * bound.output_cap as f64)
    / 1_000_000.0
    * multiplier;
  micros_ceil(dollars)
    .saturating_add(1)
    .min(BUDGET_AMOUNT_MAX)
}

#[must_use]
pub fn actual_spend(usage: &Usage) -> BudgetAmounts {
  let tokens = usage
    .input
    .saturating_add(usage.output)
    .saturating_add(usage.cache_read)
    .saturating_add(usage.cache_write);
  BudgetAmounts {
    cost_micros: micros_ceil(usage.cost.total),
    tokens: tokens.min(BUDGET_AMOUNT_MAX),
    time_ms: 0,
    tool_calls: 0,
    requests: 1,
  }
}

#[cfg(test)]
#[path = "worst_tests.rs"]
mod tests;
