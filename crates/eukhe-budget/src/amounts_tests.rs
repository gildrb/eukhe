use super::*;

fn amounts(
  cost_micros: u64,
  tokens: u64,
  time_ms: u64,
  tool_calls: u64,
  requests: u64,
) -> BudgetAmounts {
  BudgetAmounts {
    cost_micros,
    tokens,
    time_ms,
    tool_calls,
    requests,
  }
}

#[test]
fn a_dimension_without_a_limit_is_not_counted() {
  let limits = BudgetLimits {
    cost_micros: Some(5),
    tool_calls: Some(0),
    requests: Some(9),
    ..BudgetLimits::default()
  };
  assert_eq!(
    mask(amounts(1, 2, 3, 4, 5), &limits),
    amounts(1, 0, 0, 4, 5)
  );
  assert_eq!(
    limits_of(amounts(1, 0, 3, 0, 2)),
    BudgetLimits {
      cost_micros: Some(1),
      time_ms: Some(3),
      requests: Some(2),
      ..BudgetLimits::default()
    }
  );
}

#[test]
fn time_is_an_asks_duration_and_never_a_counted_amount() {
  let all = limits_of(amounts(1, 1, 1, 1, 1));
  assert_eq!(
    counted(amounts(1, 2, 3, 4, 5), &all),
    amounts(1, 2, 0, 4, 5)
  );
  assert_eq!(
    from_ask(to_ask(amounts(1, 2, 3, 4, BUDGET_AMOUNT_MAX + 1))),
    amounts(1, 2, 3, 4, BUDGET_AMOUNT_MAX)
  );
}
