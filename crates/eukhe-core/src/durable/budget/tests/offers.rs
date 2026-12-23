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

#[test]
fn a_notice_shows_what_is_left_in_each_limited_dimension() {
  let report = BudgetReport {
    session_id: "session".to_owned(),
    agent_session_id: "session".to_owned(),
    limits: BudgetLimits {
      cost_micros: Some(5_000_000),
      tokens: Some(100_000),
      time_ms: Some(600_000),
      tool_calls: Some(10),
      requests: Some(20),
    },
    free: BudgetAmounts {
      cost_micros: 12_345,
      tokens: 12_345,
      time_ms: 80_999,
      tool_calls: 7,
      requests: 3,
    },
    deadline_ms: Some(NOW_MS),
    ..BudgetReport::default()
  };
  let roomy = BudgetReport {
    limits: BudgetLimits {
      time_ms: None,
      ..report.limits
    },
    free: BudgetAmounts {
      cost_micros: 2_509_999,
      tokens: 2_340_000,
      time_ms: 0,
      tool_calls: 1,
      requests: 1,
    },
    held: BudgetAmounts {
      cost_micros: 500_000,
      tokens: 10_000,
      ..BudgetAmounts::default()
    },
    deadline_ms: None,
    ..report.clone()
  };
  let keep = BudgetAmounts {
    cost_micros: 4_200,
    tokens: 7_400,
    time_ms: 120_000,
    tool_calls: 0,
    requests: 1,
  };
  assert_eq!(
        (
            notices::set_text(&report),
            notices::low_text(&roomy, keep),
            notices::remaining(&BudgetReport::default())
        ),
        (
            "[budget] This task has a budget: $0.0123, 12.3k tokens, 1m 20s, 7 tool calls, 3 requests. Every model request and tool call reserves its worst case before it runs: plan your work to fit. In the Python kernel (the python tool) `await budget.status()` returns what is left.".to_owned(),
            "[budget] Low: $3.00, 2.3M tokens, 1 tool call, 1 request left, of which the final answer keeps $0.0042, 7.4k tokens, 0 tool calls, 1 request. Two more steps of the largest size so far would not fit. Finish what matters most; when the work budget is used up you get one final answer without tools.".to_owned(),
            "no limit".to_owned()
        )
    );
}

#[test]
fn a_reached_limit_says_what_ended_the_work_and_asks_nothing() {
  let report = BudgetReport {
    limits: tokens(100_000),
    free: BudgetAmounts {
      tokens: 3_000,
      ..BudgetAmounts::default()
    },
    ..BudgetReport::default()
  };
  let plan = eukhe_types::budget::PlanShare {
    reserve_percent: 20,
    windows: vec![eukhe_types::quota::QuotaWindow {
      label: "5h".to_owned(),
      window_minutes: Some(300),
      used_permille: 810,
      resets_at_ms: None,
    }],
    wrapped_by: 0,
  };
  let least = |dimension| BudgetAmounts::default().with(dimension, 1);
  let texts = [
    notices::wrap_up_text("tokens", &report, 2_048),
    notices::plan_wrap_text(&plan, 2_048),
    notices::request_refused("tokens"),
    notices::tool_refused("tool calls"),
    notices::REQUEST_STOPPED.to_owned(),
    notices::TOOL_STOPPED.to_owned(),
    notices::floor_text(
      BudgetDimension::Tokens,
      &tokens(9_000),
      least(BudgetDimension::Tokens),
      least(BudgetDimension::Tokens),
    ),
    crate::durable::budget::BelowFloor {
      dimension: BudgetDimension::Requests,
      limit: 1,
      source: LimitSource::Set,
      request: 1,
      keep: 1,
    }
    .to_string(),
  ];
  let asking: Vec<&String> = texts
    .iter()
    .filter(|text| {
      let lower = text.to_lowercase();
      ["?", "add budget", "/budget", "raise", "continue"]
        .iter()
        .any(|word| lower.contains(word))
    })
    .collect();
  assert_eq!(asking, Vec::<&String>::new());
  assert!(texts[0].contains("what is done, what is left, and that the tokens limit ended the work"));
  assert!(
    texts[1].contains("what is done, what is left, and that the plan's 5h window ended the work")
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
