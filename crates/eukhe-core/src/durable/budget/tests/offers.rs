use super::*;

#[test]
fn every_offer_is_its_requests_worst_case() {
  let cost = ModelCost {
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
  };
  let facts = CostFacts {
    cost: &cost,
    price_multiplier: 2.0,
    output_extra: 8_000,
    max_output: 64_000,
    final_ms: 120_000,
  };
  let input = 150_000;
  let ladder = vec![16_384, 8_192, 4_096, 2_048, 1_024];
  assert_eq!(
    offers(&facts, input, 16_384, 600_000),
    (
      facts.final_need(input, 1_024),
      ladder.clone(),
      ladder
        .iter()
        .map(|cap| facts.amount(input, *cap, 600_000))
        .collect::<Vec<_>>()
    )
  );
  assert_eq!(
    (
      facts.amount(input, 1_024, 600_000),
      offers(&facts, input, 1_500, 20_000).1,
      offers(&facts, input, 500, 20_000).1
    ),
    (
      BudgetAmounts {
        cost_micros: facts.amount(input, 1_024, 600_000).cost_micros,
        tokens: input + 1_024 + 8_000,
        time_ms: 600_000,
        tool_calls: 0,
        requests: 1,
      },
      vec![1_500, 1_024],
      vec![500]
    )
  );
}

#[tokio::test]
async fn a_run_counts_the_tool_calls_that_run_a_program() {
  let fixture = Fixture::new();
  fixture.gate.set(tokens(100_000)).unwrap();
  let mut outcomes = Vec::new();
  for name in ["bash", "read", "python"] {
    outcomes.push(
      fixture
        .gate
        .gated_call(
          crate::durable::budget::tools::tool_label(name),
          BACKGROUND_CONTEXT.clone(),
          |_cx| async { "ran" },
        )
        .await,
    );
  }
  assert_eq!(
    (outcomes, fixture.gate.report().unwrap().program_runs),
    (
      vec![
        ToolOutcome::Ran("ran"),
        ToolOutcome::Ran("ran"),
        ToolOutcome::Ran("ran")
      ],
      2
    )
  );
}
