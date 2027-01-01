use eukhe_bend::rules::budget::{Amt, Ask};
use eukhe_types::budget::{BudgetAmounts, BudgetDimension, BudgetLimits, BUDGET_AMOUNT_MAX};

pub(crate) fn balance(amounts: BudgetAmounts) -> Amt {
  Amt {
    cost: amounts.cost_micros,
    tok: amounts.tokens,
    calls: amounts.tool_calls,
    reqs: amounts.requests,
  }
}

pub(crate) fn to_amt(amounts: BudgetAmounts) -> Amt {
  Amt {
    cost: amounts.cost_micros.min(BUDGET_AMOUNT_MAX),
    tok: amounts.tokens.min(BUDGET_AMOUNT_MAX),
    calls: amounts.tool_calls.min(BUDGET_AMOUNT_MAX),
    reqs: amounts.requests.min(BUDGET_AMOUNT_MAX),
  }
}

pub(crate) fn to_ask(amounts: BudgetAmounts) -> Ask {
  Ask {
    amt: to_amt(amounts),
    ms: amounts.time_ms.min(BUDGET_AMOUNT_MAX),
  }
}

pub(crate) fn from_amt(amt: Amt) -> BudgetAmounts {
  BudgetAmounts {
    cost_micros: amt.cost,
    tokens: amt.tok,
    time_ms: 0,
    tool_calls: amt.calls,
    requests: amt.reqs,
  }
}

pub(crate) fn from_ask(ask: Ask) -> BudgetAmounts {
  BudgetAmounts {
    time_ms: ask.ms,
    ..from_amt(ask.amt)
  }
}

pub(crate) fn add(a: BudgetAmounts, b: BudgetAmounts) -> BudgetAmounts {
  BudgetAmounts {
    cost_micros: a.cost_micros.saturating_add(b.cost_micros),
    tokens: a.tokens.saturating_add(b.tokens),
    time_ms: a.time_ms.saturating_add(b.time_ms),
    tool_calls: a.tool_calls.saturating_add(b.tool_calls),
    requests: a.requests.saturating_add(b.requests),
  }
}

pub(crate) fn sub(a: BudgetAmounts, b: BudgetAmounts) -> BudgetAmounts {
  BudgetDimension::ALL.into_iter().fold(a, |left, dimension| {
    left.with(dimension, a.get(dimension).saturating_sub(b.get(dimension)))
  })
}

pub(crate) fn limits_amounts(limits: &BudgetLimits) -> BudgetAmounts {
  BudgetDimension::ALL
    .into_iter()
    .fold(BudgetAmounts::default(), |amounts, dimension| {
      amounts.with(dimension, limits.get(dimension).unwrap_or(0))
    })
}

pub(crate) fn counted(amounts: BudgetAmounts, limits: &BudgetLimits) -> BudgetAmounts {
  from_amt(to_amt(mask(amounts, limits)))
}

#[must_use]
pub(crate) fn deadline_ms(limits: &BudgetLimits, now: u64) -> Option<u64> {
  limits.time_ms.map(|ms| now.saturating_add(ms))
}

#[must_use]
pub fn mask(amounts: BudgetAmounts, limits: &BudgetLimits) -> BudgetAmounts {
  BudgetDimension::ALL
    .into_iter()
    .filter(|&dimension| limits.get(dimension).is_some())
    .fold(BudgetAmounts::default(), |masked, dimension| {
      masked.with(dimension, amounts.get(dimension))
    })
}

pub(crate) fn unlimited(amounts: BudgetAmounts, limits: &BudgetLimits) -> BudgetAmounts {
  let kept = BudgetDimension::ALL
    .into_iter()
    .filter(|&dimension| limits.get(dimension).is_none())
    .fold(BudgetAmounts::default(), |kept, dimension| {
      kept.with(dimension, amounts.get(dimension))
    });
  from_amt(to_amt(kept))
}

#[must_use]
pub fn limits_of(amounts: BudgetAmounts) -> BudgetLimits {
  BudgetDimension::ALL
    .into_iter()
    .fold(BudgetLimits::default(), |limits, dimension| {
      let amount = amounts.get(dimension);
      if amount == 0 {
        limits
      } else {
        limits.with(dimension, Some(amount))
      }
    })
}

#[cfg(test)]
#[path = "amounts_tests.rs"]
mod tests;
