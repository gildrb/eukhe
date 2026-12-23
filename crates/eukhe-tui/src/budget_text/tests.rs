use super::*;
use eukhe_types::budget::{BudgetLimits, BudgetSources, RunKind};

const NOW_MS: u64 = 1_800_000_000_000 - 410_000;

fn report(phase: BudgetPhase, short: Option<BudgetDimension>) -> BudgetReport {
  BudgetReport {
    session_id: "sess-1".to_string(),
    agent_session_id: "sess-1".to_string(),
    limits: BudgetLimits {
      cost_micros: Some(2_000_000),
      tokens: Some(200_000),
      time_ms: Some(600_000),
      tool_calls: Some(50),
      requests: Some(30),
    },
    free: BudgetAmounts {
      cost_micros: 1_580_000,
      tokens: 169_000,
      time_ms: 410_000,
      tool_calls: 38,
      requests: 27,
    },
    held: BudgetAmounts {
      cost_micros: 20_000,
      tokens: 1_000,
      tool_calls: 1,
      requests: 1,
      ..BudgetAmounts::default()
    },
    spent: BudgetAmounts {
      cost_micros: 300_000,
      tokens: 20_000,
      tool_calls: 9,
      requests: 2,
      ..BudgetAmounts::default()
    },
    lent: BudgetAmounts {
      cost_micros: 100_000,
      tokens: 10_000,
      tool_calls: 2,
      ..BudgetAmounts::default()
    },
    over: BudgetAmounts::default(),
    phase,
    short,
    deadline_ms: Some(1_800_000_000_000),
    parent_session_id: None,
    kind: None,
    sources: eukhe_types::budget::BudgetSources::default(),
    program_runs: 0,
    plan: None,
    next: None,
  }
}

#[test]
fn the_report_line_names_use_time_left_phase_and_overrun() {
  let overrun = BudgetReport {
    over: BudgetAmounts {
      cost_micros: 10_000,
      tokens: 1_200,
      ..BudgetAmounts::default()
    },
    ..report(BudgetPhase::Exhausted, Some(BudgetDimension::ToolCalls))
  };
  let tokens_only = BudgetReport {
    limits: BudgetLimits {
      tokens: Some(1_500_000),
      ..BudgetLimits::default()
    },
    over: BudgetAmounts {
      cost_micros: 300,
      ..BudgetAmounts::default()
    },
    deadline_ms: None,
    ..report(BudgetPhase::WrapUp, Some(BudgetDimension::Tokens))
  };
  let working = report(BudgetPhase::Working, None);
  let all = "3/30 requests, 12/50 tool calls, 6m 50s left, $0.42/$2.00, 31.0k/200k tok (set)";
  assert_eq!(
    [
      report_line(&working, NOW_MS),
      report_line(&working, NOW_MS + 400_000),
      report_line(&working, NOW_MS + 500_000),
      report_line(
        &report(BudgetPhase::WrapUp, Some(BudgetDimension::Cost)),
        NOW_MS
      ),
      report_line(
        &report(BudgetPhase::Exhausted, Some(BudgetDimension::Time)),
        NOW_MS
      ),
      report_line(&report(BudgetPhase::Exhausted, None), NOW_MS),
      report_line(&overrun, NOW_MS),
      report_line(&tokens_only, NOW_MS),
      report_line(&BudgetReport::default(), NOW_MS),
    ],
    [
      format!("budget: {all}"),
      "budget: 3/30 requests, 12/50 tool calls, 10s left, $0.42/$2.00, 31.0k/200k tok (set)"
        .to_string(),
      "budget: 3/30 requests, 12/50 tool calls, 0s left, $0.42/$2.00, 31.0k/200k tok (set)"
        .to_string(),
      format!("budget: {all}; wrap-up"),
      format!("budget: {all}; exhausted (time)"),
      format!("budget: {all}; exhausted"),
      format!("budget: {all}; exhausted (tool calls); over $0.01, 1.2k tok"),
      "budget: 31.0k/1.5M tok (set); $0.42, 3 requests, 12 tool calls; wrap-up; over $0.0003"
        .to_string(),
      "budget: until finished (default)".to_string(),
    ]
  );
}

fn run(kind: RunKind, limits: BudgetLimits, sources: BudgetSources) -> BudgetReport {
  BudgetReport {
    session_id: "sess-1".to_string(),
    agent_session_id: "sess-1".to_string(),
    limits,
    spent: BudgetAmounts {
      cost_micros: 420_000,
      tokens: 31_000,
      tool_calls: 41,
      requests: 12,
      ..BudgetAmounts::default()
    },
    deadline_ms: limits.time_ms.map(|_| NOW_MS + 14_280_000),
    kind: Some(kind),
    sources,
    program_runs: 3,
    ..BudgetReport::default()
  }
}

fn limits_on() -> BudgetReport {
  run(
    RunKind::Interactive,
    BudgetLimits {
      time_ms: Some(14_400_000),
      tool_calls: Some(4_000),
      requests: Some(3_200),
      ..BudgetLimits::default()
    },
    BudgetSources {
      cost_micros: LimitSource::Set,
      time_ms: LimitSource::LimitsProfile,
      tool_calls: LimitSource::LimitsProfile,
      requests: LimitSource::LimitsProfile,
      ..BudgetSources::default()
    },
  )
}

#[test]
fn the_budget_line_groups_dimensions_by_source() {
  let until_finished = run(
    RunKind::Headless,
    BudgetLimits::default(),
    BudgetSources::default(),
  );
  let preset = run(
    RunKind::Interactive,
    BudgetLimits {
      requests: Some(800),
      ..BudgetLimits::default()
    },
    BudgetSources {
      requests: LimitSource::Preset("quick".to_string()),
      time_ms: LimitSource::Set,
      ..BudgetSources::default()
    },
  );
  assert_eq!(
        [
            report_line(&limits_on(), NOW_MS),
            report_line(&until_finished, NOW_MS),
            report_line(&preset, NOW_MS),
            status_text(&limits_on(), NOW_MS),
            status_text(&until_finished, NOW_MS),
            status_text(&preset, NOW_MS),
        ],
        [
            "budget: 12/3,200 requests, 41/4,000 tool calls, 3h 58m left (limits on); $0.42 spent, no money limit (set); 31.0k tok; 3 program runs (unconfined, a lower bound)",
            "budget: until finished (default); spent $0.42, 31.0k tok, 12 requests, 41 tool calls; 3 program runs (unconfined, a lower bound)",
            "budget: 12/800 requests (/b quick); no time limit (set); $0.42, 31.0k tok, 41 tool calls; 3 program runs (unconfined, a lower bound)",
            "12/3,200 req, 41/4,000 calls, 3h 58m left (limits on)",
            "until finished",
            "12/800 req (/b quick)",
        ]
    );
}

#[test]
fn the_report_detail_adds_the_deadline_and_the_owner() {
  let child = BudgetReport {
    agent_session_id: "sess-2".to_string(),
    limits: BudgetLimits {
      requests: Some(30),
      ..BudgetLimits::default()
    },
    deadline_ms: None,
    ..report(BudgetPhase::Working, None)
  };
  assert_eq!(
        [
            report_detail(&report(BudgetPhase::Working, None), NOW_MS),
            report_detail(&child, NOW_MS),
        ],
        [
            "budget: 3/30 requests, 12/50 tool calls, 6m 50s left, $0.42/$2.00, 31.0k/200k tok (set); deadline 2027-01-15 08:00:00 UTC",
            "budget: 3/30 requests (set); $0.42, 31.0k tok, 12 tool calls; from the budget of sess-1",
        ]
    );
}

#[test]
fn amounts_read_in_the_units_of_their_size() {
  assert_eq!(
    [
      dollars(0),
      dollars(1),
      dollars(4_999),
      dollars(5_000),
      dollars(1_234_567),
      tokens(999),
      tokens(1_000),
      tokens(99_999),
      tokens(100_000),
      tokens(2_540_000),
      tokens(250_000_000),
      duration(999),
      duration(59_000),
      duration(60_000),
      duration(3_600_000),
      duration(7_530_000),
      utc_time(0),
      utc_time(951_782_400_000),
      utc_time(1_762_873_327_000),
    ],
    [
      "$0.00",
      "$0.0001",
      "$0.0050",
      "$0.01",
      "$1.23",
      "999",
      "1.0k",
      "99.9k",
      "100k",
      "2.5M",
      "250M",
      "0s",
      "59s",
      "1m",
      "1h",
      "2h 5m",
      "1970-01-01 00:00:00 UTC",
      "2000-02-29 00:00:00 UTC",
      "2025-11-11 15:02:07 UTC",
    ]
  );
}

#[test]
fn the_audit_line_says_exact_or_where_it_breaks() {
  let settled = BudgetAmounts {
    cost_micros: 420_000,
    tokens: 31_000,
    tool_calls: 12,
    requests: 3,
    ..BudgetAmounts::default()
  };
  let audit = |spent: BudgetAmounts, exact: bool, first_mismatch: Option<u64>| BudgetAudit {
    records: 14,
    settled,
    spent,
    exact,
    first_mismatch,
  };
  assert_eq!(
        [
            audit_line(&audit(settled, true, None)),
            audit_line(&audit(settled, false, Some(7))),
            audit_line(&audit(BudgetAmounts::default(), false, None)),
        ],
        [
            "ledger exact: 14 records, settled $0.42, 31.0k tok, 12 calls, 3 req",
            "ledger MISMATCH at record 7",
            "ledger MISMATCH: 14 records, settled $0.42, 31.0k tok, 12 calls, 3 req but reports nothing spent",
        ]
    );
}

#[test]
fn limits_for_the_next_run_read_as_next_run() {
  let report = BudgetReport {
    next: Some(eukhe_types::budget::NextRun {
      limits: eukhe_types::budget::RunLimits {
        cost_micros: Some(LimitValue::At(5_000_000)),
        time_ms: Some(LimitValue::Unlimited),
        ..eukhe_types::budget::RunLimits::default()
      },
      added: BudgetAmounts {
        requests: 3,
        ..BudgetAmounts::default()
      },
    }),
    ..BudgetReport::default()
  };
  assert_eq!(
    (report_line(&report, NOW_MS), status_text(&report, NOW_MS)),
    (
      "budget: until finished (default); next run: +3 requests, no time limit, $5.00".to_owned(),
      "until finished; next run: +3 requests, no time limit, $5.00".to_owned()
    )
  );
}
