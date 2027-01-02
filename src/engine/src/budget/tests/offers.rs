use super::*;

#[test]
fn every_offer_is_its_requests_worst_case() -> anyhow::Result<()> {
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
    cache_write_1h_multiplier: Some(3.0),
    output_extra: 8_000,
    max_output: 64_000,
    final_ms: 120_000,
  };
  let input = 150_000;
  let (keep, caps, amounts) = offers(&facts, input, 16_384, 600_000);
  assert_eq!(caps, [16_384, 8_192, 4_096, 2_048, 1_024]);
  assert_eq!(offers(&facts, input, 1_500, 20_000).1, [1_500, 1_024]);
  assert_eq!(offers(&facts, input, 500, 20_000).1, [500]);
  assert_eq!(amounts.len(), caps.len());
  for (cap, amount) in caps.into_iter().zip(amounts) {
    let output = cap + 8_000;
    let billed = u32::try_from((input * 9 + output * 15) * 2)?;
    let rounded = eukhe_budget::micros_ceil(f64::from(billed) / 1_000_000.0);
    assert_eq!(amount.cost_micros, rounded + 1);
    assert_eq!(amount.tokens, input + output);
    assert_eq!(amount.time_ms, 600_000);
    assert_eq!(amount.tool_calls, 0);
    assert_eq!(amount.requests, 1);
  }
  assert_eq!(keep, facts.final_need(input, 1_024));
  Ok(())
}

#[tokio::test]
async fn side_requests_reserve_the_models_billed_long_write_rate() -> anyhow::Result<()> {
  for id in ["priced", "claude-priced"] {
    let fixture = Fixture::priced(
      id,
      ModelCost {
        input: 4.0,
        cache_read: 1.0,
        cache_write: 5.0,
        ..ModelCost::default()
      },
    );
    let context = chat("name the session");
    let input = fixture.input_tokens(&context);
    let mut usage = Usage {
      cache_write: input,
      cache_write_1h: Some(input),
      ..Usage::default()
    };
    eukhe_ai::models::calculate_cost(&fixture.faux.get_model(), &mut usage);
    let billed = actual_spend(&usage).cost_micros;
    let limits = |cost_micros| BudgetLimits {
      cost_micros: Some(cost_micros),
      ..BudgetLimits::default()
    };
    fixture.gate.set(limits(billed - 1))?;
    let refused = fixture.request(context.clone()).await;
    assert_eq!(refused.stop_reason, StopReason::Error, "{id}");
    assert_eq!(fixture.faux.state().call_count, 0, "{id}");

    fixture.gate.set(limits(billed + 1))?;
    let admitted = fixture.request(context).await;
    assert_eq!(admitted.stop_reason, StopReason::Stop, "{id}");
    assert_eq!(fixture.faux.state().call_count, 1, "{id}");
  }
  Ok(())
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
          crate::budget::tools::tool_label(name),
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
