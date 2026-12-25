use eukhe_types::budget::{BudgetAmounts, BUDGET_AMOUNT_MAX};
use eukhe_types::pi_ai::{ModelCost, ModelCostRates, Usage};

/// The multiplier of the input price that bounds a 1h cache write (the
/// highest row of the rulebook's `cache_write_1h_prices`).
const LONG_CACHE_WRITE_MULTIPLIER: f64 = 2.0;

/// What bounds a model request before it is sent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RequestBound {
  /// An upper bound of the request's input tokens: a tokenizer's count
  /// where one is available, else an estimate scaled up by the caller.
  /// They are charged at the worst input-side price.
  pub input_tokens: u64,
  /// An upper bound of the input tokens the whole request is billed for
  /// (plain, cached and written): a price tier applies only to a request
  /// whose input passes the tier's threshold, so only the tiers whose
  /// threshold lies below this bound are priced. Usually
  /// `input_tokens`; the request's own input bound when only a part of
  /// its spend is priced.
  pub billed_input_tokens: u64,
  /// The request's output cap (`max_tokens`): the provider stops there.
  pub output_cap: u64,
  /// The price multiplier of the service tier the request asks for
  /// (1.0: the list price).
  pub price_multiplier: f64,
}

/// `dollars` in micro-dollars, rounded up, within a budget's range. A
/// negative or not-a-number cost is zero.
#[must_use]
#[allow(
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  clippy::cast_precision_loss
)] // The value is clamped to [0, BUDGET_AMOUNT_MAX], far below 2^53.
pub fn micros_ceil(dollars: f64) -> u64 {
  ((dollars * 1_000_000.0).ceil() as u64).min(BUDGET_AMOUNT_MAX)
}

fn input_rate(rates: ModelCostRates) -> f64 {
  rates
    .input
    .max(rates.cache_read)
    .max(rates.cache_write)
    .max(rates.input * LONG_CACHE_WRITE_MULTIPLIER)
}

/// The most the request can cost, in micro-dollars: every input token at
/// the highest input-side price (plain input, cache read, cache write, 1h
/// cache write) of the base prices and of every tier the request can reach
/// (the price table applies a tier when the billed input passes its
/// threshold, and the billed input is at most `billed_input_tokens`), the
/// whole output cap at the highest output price of the same tiers, times
/// the service tier's multiplier (never below 1), plus one micro-dollar:
/// the price table's own sum of the same terms, in another order of
/// floating-point operations, never rounds past it.
#[must_use]
#[allow(clippy::cast_precision_loss)] // Token counts are far below 2^53.
pub fn worst_case_cost_micros(cost: &ModelCost, bound: RequestBound) -> u64 {
  let (input, output) = cost
    .tiers
    .iter()
    .flatten()
    .filter(|tier| bound.billed_input_tokens > tier.input_tokens_above)
    .fold(
      (input_rate(cost.rates()), cost.output),
      |(input, output), tier| (input.max(input_rate(tier.rates())), output.max(tier.output)),
    );
  // f64::max returns the other operand for a NaN multiplier: a missing
  // one is the list price, and none is below it.
  let multiplier = bound.price_multiplier.max(1.0);
  let dollars = (input * bound.input_tokens as f64 + output * bound.output_cap as f64)
    / 1_000_000.0
    * multiplier;
  micros_ceil(dollars)
    .saturating_add(1)
    .min(BUDGET_AMOUNT_MAX)
}

/// What a finished request spent: the cost its usage reports (rounded up
/// to a micro-dollar), every token the provider billed (input, output,
/// cache reads and writes), and the one request. It made no tool call;
/// time is the budget's deadline, not a spend.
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
