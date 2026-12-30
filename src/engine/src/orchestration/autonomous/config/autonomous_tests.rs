use super::*;

/// The removed own limits and gates map onto the budget and the
/// checks, and name their replacement.
#[test]
fn removed_options_map_onto_the_budget_and_the_checks() {
  let config = AgentAutonomousConfig {
    enabled: Some(true),
    max_continuations: Some(5),
    max_turns: Some(4),
    max_tokens: Some(UNLIMITED_AUTONOMOUS_LIMIT),
    timeout_ms: Some(60_000),
    gates: Some(AgentAutonomousGateConfig {
      commands: Some(vec!["make check".to_owned()]),
      max_retries: Some(2),
      timeout_ms: Some(9_000),
    }),
    ..AgentAutonomousConfig::default()
  };
  assert_eq!(
            (
                config.limits(),
                config.gate_checks(),
                config.max_returns(),
                config.deprecation_note(),
            ),
            (
                RunLimits {
                    requests: Some(LimitValue::At(4)),
                    tokens: Some(LimitValue::Unlimited),
                    time_ms: Some(LimitValue::At(60_000)),
                    ..RunLimits::default()
                },
                vec![CheckSpec::Command {
                    command: "make check".to_owned(),
                    expect: 0,
                    timeout_ms: Some(9_000),
                    protect: Vec::new(),
                    strength: None,
                }],
                Some(2),
                Some("Autonomous options are deprecated: its limits are the run's budget (/budget); its gates and continuations are acceptance checks (/accept).".to_owned()),
            )
        );
}

/// A plain `on` names nothing deprecated.
#[test]
fn a_plain_config_has_no_note() {
  let config = AgentAutonomousConfig {
    enabled: Some(true),
    ..AgentAutonomousConfig::default()
  };
  assert_eq!(
    (
      config.limits(),
      config.gate_checks(),
      config.max_returns(),
      config.deprecation_note()
    ),
    (RunLimits::default(), Vec::new(), None, None)
  );
}
