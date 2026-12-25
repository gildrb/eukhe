use super::*;

#[test]
fn a_limit_is_a_number_or_unlimited_on_the_wire_and_unlimited_is_not_counted() {
  let asked = RunLimits {
    cost_micros: Some(LimitValue::Unlimited),
    requests: Some(LimitValue::At(3)),
    ..RunLimits::default()
  };
  let wire = serde_json::json!({"costMicros": "unlimited", "requests": 3});
  assert_eq!(serde_json::to_value(asked).unwrap(), wire);
  assert_eq!(serde_json::from_value::<RunLimits>(wire).unwrap(), asked);
  assert!(serde_json::from_value::<RunLimits>(serde_json::json!({"tokens": "lots"})).is_err());
  assert_eq!(
    asked.counted(),
    BudgetLimits {
      requests: Some(3),
      ..BudgetLimits::default()
    }
  );
}

#[test]
fn a_report_of_a_run_names_its_kind_sources_and_programs_on_the_wire() {
  let report = BudgetReport {
    kind: Some(RunKind::Loop),
    sources: BudgetSources {
      cost_micros: LimitSource::Preset("deep".to_owned()),
      requests: LimitSource::Set,
      ..BudgetSources::default()
    },
    program_runs: 2,
    ..BudgetReport::default()
  };
  let wire = serde_json::to_value(&report).unwrap();
  assert_eq!(
    (
      &wire["kind"],
      &wire["sources"]["costMicros"],
      &wire["sources"]["tokens"],
      &wire["programRuns"]
    ),
    (
      &serde_json::json!("loop"),
      &serde_json::json!({"source": "preset", "name": "deep"}),
      &serde_json::json!({"source": "until_finished"}),
      &serde_json::json!(2),
    )
  );
  assert_eq!(
    serde_json::from_value::<BudgetReport>(wire).unwrap(),
    report
  );
}
