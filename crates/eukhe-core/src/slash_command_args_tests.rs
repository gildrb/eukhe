use super::*;

/// The arguments reach the compiled core and map to the session's
/// types: a task, `/autonomous on` with named limits (the others
/// unlimited) and a gate, a usage error; the removed `/goal` answers
/// only its pointer, whatever it is given.
#[test]
fn slash_arguments_map_to_session_commands() {
  assert_eq!(
    [
      parse_auto_command(AutoName::Auto, "ship it"),
      parse_auto_command(AutoName::Autonomous, "on --max-turns 5 --gate=ls"),
    ],
    [
      Ok(AutonomousCommand::Task {
        text: "ship it".to_string(),
      }),
      Ok(AutonomousCommand::On {
        config: AgentAutonomousConfig {
          max_continuations: Some(UNLIMITED_AUTONOMOUS_LIMIT),
          max_turns: Some(5),
          max_tokens: Some(UNLIMITED_AUTONOMOUS_LIMIT),
          timeout_ms: Some(UNLIMITED_AUTONOMOUS_LIMIT),
          gates: Some(AgentAutonomousGateConfig {
            commands: Some(vec!["ls".to_string()]),
            max_retries: None,
            timeout_ms: None,
          }),
          ..AgentAutonomousConfig::default()
        },
      }),
    ]
  );
  assert!(
    parse_auto_command(AutoName::Auto, "status now").is_err_and(|error| error
      .text
      .starts_with("Unexpected autonomous argument: now. Usage: /auto [status|off|<task>]"))
  );
  for args in ["", "--budget 5000 ship it", "resume", "status"] {
    assert_eq!(goal_pointer(args), "/goal is removed: use /auto");
  }
}

/// The run's state, its continuations and its last stop; limits and
/// checks name their commands.
#[test]
fn autonomous_status_format() {
  let status = |enabled, last_stop| {
    format_autonomous_status(&AgentAutonomousStatus {
      enabled,
      continuations_used: 1_200,
      started_at: None,
      last_stop,
      budget: None,
    })
  };
  assert_eq!(
            [
                status(true, None),
                status(
                    false,
                    Some(crate::autonomous::AutonomousStop::Checks(
                        eukhe_types::acceptance::AcceptanceLabel::Failed
                    ))
                ),
                status(false, Some(crate::autonomous::AutonomousStop::Budget)),
            ],
            [
                "[autonomous-status: on]\n\nContinuations: 1,200. Limits: /budget. Checks: /accept status.",
                "[autonomous-status: off]\n\nContinuations: 1,200. Last stop: the checks ended the claim: failed. Limits: /budget. Checks: /accept status.",
                "[autonomous-status: off]\n\nContinuations: 1,200. Last stop: the run's work budget is used up. Limits: /budget. Checks: /accept status.",
            ]
            .map(str::to_owned)
        );
}
