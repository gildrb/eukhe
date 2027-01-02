use super::*;
use eukhe_types::pi_ai::{ModelCostTier, UsageCost};

fn cost() -> ModelCost {
  ModelCost {
    input: 3.0,
    output: 15.0,
    cache_read: 0.3,
    cache_write: 3.75,
    tiers: Some(vec![ModelCostTier {
      input: 6.0,
      output: 22.5,
      cache_read: 0.6,
      cache_write: 7.5,
      input_tokens_above: 200_000,
    }]),
  }
}

/// The cost `eukhe_ai::models::calculate_cost` computes for `usage`
/// at `rates` (its formula, restated: the reference the bound is
/// tested against).
#[allow(clippy::cast_precision_loss)]
fn billed(rates: ModelCostRates, usage: &Usage, long_multiplier: f64) -> f64 {
  let long = usage.cache_write_1h.unwrap_or(0) as f64;
  let short = usage.cache_write as f64 - long;
  (rates.input * usage.input as f64
    + rates.output * usage.output as f64
    + rates.cache_read * usage.cache_read as f64
    + rates.cache_write * short
    + rates.input * long_multiplier * long)
    / 1_000_000.0
}

#[test]
fn the_worst_case_bounds_every_usage_within_the_request_at_every_tier() {
  let cost = cost();
  let bound = RequestBound {
    input_tokens: 250_000,
    billed_input_tokens: 250_000,
    output_cap: 8_000,
    price_multiplier: 1.0,
    cache_write_1h_multiplier: Some(3.0),
  };
  let worst = worst_case_cost_micros(&cost, bound);
  // every split of the input between plain, cached and written
  // tokens, with any output up to the cap, at either tier
  for (input, cache_read, cache_write, long) in [
    (250_000, 0, 0, 0),
    (0, 250_000, 0, 0),
    (0, 0, 250_000, 0),
    (0, 0, 250_000, 250_000),
    (100_000, 100_000, 50_000, 25_000),
  ] {
    for output in [0, 1, 8_000] {
      let usage = Usage {
        input,
        output,
        cache_read,
        cache_write,
        cache_write_1h: Some(long),
        ..Usage::default()
      };
      for rates in [cost.rates(), cost.tiers.as_ref().unwrap()[0].rates()] {
        let actual = micros_ceil(billed(rates, &usage, 3.0));
        assert!(
          actual <= worst,
          "usage {usage:?} costs {actual} past the worst case {worst}"
        );
      }
    }
  }
}

/// The rates the price table applies to `usage` (its tier choice,
/// restated: the tier of the highest threshold the billed input
/// passes).
fn table_rates(cost: &ModelCost, usage: &Usage) -> ModelCostRates {
  let billed_input = usage.input + usage.cache_read + usage.cache_write;
  cost
    .tiers
    .iter()
    .flatten()
    .filter(|tier| billed_input > tier.input_tokens_above)
    .max_by_key(|tier| tier.input_tokens_above)
    .map_or_else(|| cost.rates(), ModelCostTier::rates)
}

#[test]
fn the_worst_case_bounds_the_price_table_at_every_input_up_to_the_bound() {
  let cost = cost();
  for most in [1_000, 199_999, 200_000, 200_001, 400_000] {
    let bound = RequestBound {
      input_tokens: most,
      billed_input_tokens: most,
      output_cap: 8_000,
      price_multiplier: 1.0,
      cache_write_1h_multiplier: Some(2.0),
    };
    let worst = worst_case_cost_micros(&cost, bound);
    for total in [1, most / 2, most] {
      for (input, cache_read, cache_write, long) in [
        (total, 0, 0, 0),
        (0, total, 0, 0),
        (0, 0, total, 0),
        (0, 0, total, total),
        (
          total - total / 2,
          total / 4,
          total / 2 - total / 4,
          total / 8,
        ),
      ] {
        for output in [0, 8_000] {
          let usage = Usage {
            input,
            output,
            cache_read,
            cache_write,
            cache_write_1h: Some(long),
            ..Usage::default()
          };
          let actual = micros_ceil(billed(table_rates(&cost, &usage), &usage, 2.0));
          assert!(
            actual <= worst,
            "usage {usage:?} costs {actual} past the worst case {worst}"
          );
        }
      }
    }
  }
}

/// A request whose input cannot reach a tier's threshold is priced at
/// the prices below it: an 11k-token request to a model with a
/// long-context tier above 100k tokens ($0.1/M input, $0.5/M output
/// below; $0.5/M and $2.5/M above).
#[test]
fn a_tier_the_input_cannot_reach_is_not_priced() {
  let cost = ModelCost {
    input: 0.1,
    output: 0.5,
    cache_read: 0.01,
    cache_write: 0.125,
    tiers: Some(vec![ModelCostTier {
      input: 0.5,
      output: 2.5,
      cache_read: 0.05,
      cache_write: 0.625,
      input_tokens_above: 100_000,
    }]),
  };
  let bound = |input| RequestBound {
    input_tokens: input,
    billed_input_tokens: input,
    output_cap: 8_000,
    price_multiplier: 1.0,
    cache_write_1h_multiplier: Some(2.0),
  };
  // 10727 input tokens at the 1h write bound ($0.2/M), 8000 output
  // tokens at $0.5/M, and the micro-dollar of rounding slack
  assert_eq!(
    worst_case_cost_micros(&cost, bound(10_727)),
    2_146 + 4_000 + 1
  );
  // at the threshold the tier is still out of reach; past it, it is
  // priced ($1/M input at the 1h write bound, $2.5/M output)
  assert_eq!(
    worst_case_cost_micros(&cost, bound(100_000)),
    20_000 + 4_000 + 1
  );
  assert_eq!(
    worst_case_cost_micros(&cost, bound(100_001)),
    100_001 + 20_000 + 1
  );
}

#[test]
fn the_bound_uses_the_more_expensive_of_short_and_long_writes() {
  let flat = ModelCost {
    input: 1.0,
    output: 5.0,
    cache_read: 0.1,
    cache_write: 1.25,
    tiers: None,
  };
  for (cache_write_1h_multiplier, input_charge) in
    [(None, 1_250), (Some(0.75), 1_250), (Some(2.0), 2_000)]
  {
    let worst = worst_case_cost_micros(
      &flat,
      RequestBound {
        input_tokens: 1_000,
        billed_input_tokens: 1_000,
        output_cap: 100,
        price_multiplier: 1.0,
        cache_write_1h_multiplier,
      },
    );
    assert_eq!(worst, input_charge + 500 + 1);
  }
}

#[test]
fn a_service_tier_scales_the_worst_case_and_never_lowers_it() {
  let flat = ModelCost {
    input: 1.0,
    output: 1.0,
    cache_read: 1.0,
    cache_write: 1.0,
    tiers: None,
  };
  let bound = |price_multiplier| RequestBound {
    input_tokens: 1_000_000,
    billed_input_tokens: 1_000_000,
    output_cap: 0,
    price_multiplier,
    cache_write_1h_multiplier: Some(2.0),
  };
  assert_eq!(worst_case_cost_micros(&flat, bound(1.0)), 2_000_001);
  assert_eq!(worst_case_cost_micros(&flat, bound(2.0)), 4_000_001);
  assert_eq!(worst_case_cost_micros(&flat, bound(0.5)), 2_000_001);
}

#[test]
fn a_cost_is_rounded_up_to_a_micro_dollar_and_kept_in_range() {
  assert_eq!(micros_ceil(0.0), 0);
  assert_eq!(micros_ceil(-1.0), 0);
  assert_eq!(micros_ceil(f64::NAN), 0);
  assert_eq!(micros_ceil(0.000_000_1), 1);
  assert_eq!(micros_ceil(1.5), 1_500_000);
  assert_eq!(micros_ceil(1e12), BUDGET_AMOUNT_MAX);
}

#[test]
fn the_actual_spend_counts_every_billed_token_and_the_reported_cost() {
  let usage = Usage {
    input: 10,
    output: 20,
    cache_read: 30,
    cache_write: 40,
    cost: UsageCost {
      total: 0.001_234_5,
      ..UsageCost::default()
    },
    ..Usage::default()
  };
  assert_eq!(
    actual_spend(&usage),
    BudgetAmounts {
      cost_micros: 1_235,
      tokens: 100,
      time_ms: 0,
      tool_calls: 0,
      requests: 1,
    }
  );
}
