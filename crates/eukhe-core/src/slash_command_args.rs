use eukhe_bend::rules::slash_args::{self, AutoArgs, AutoName, Limit};
use eukhe_types::budget::grouped_count;

use crate::autonomous::{
  AgentAutonomousConfig, AgentAutonomousGateConfig, AgentAutonomousStatus,
  UNLIMITED_AUTONOMOUS_LIMIT,
};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{text}")]
pub struct SlashArgsRefusal {
  pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AutonomousCommand {
  Status,
  On { config: AgentAutonomousConfig },
  Off,
  Task { text: String },
}

/// # Errors
pub fn parse_auto_command(
  name: AutoName,
  args: &str,
) -> Result<AutonomousCommand, SlashArgsRefusal> {
  command(slash_args::auto(name, args))
}

#[must_use]
pub fn goal_pointer(args: &str) -> String {
  slash_args::goal_pointer(args)
}

fn command(args: AutoArgs) -> Result<AutonomousCommand, SlashArgsRefusal> {
  match args {
    AutoArgs::Status => Ok(AutonomousCommand::Status),
    AutoArgs::Off => Ok(AutonomousCommand::Off),
    AutoArgs::Task { text } => Ok(AutonomousCommand::Task { text }),
    AutoArgs::Error(text) => Err(SlashArgsRefusal { text }),
    AutoArgs::On(options) => Ok(AutonomousCommand::On {
      config: AgentAutonomousConfig {
        max_continuations: options.max_continuations.map(limit),
        max_turns: options.max_turns.map(limit),
        max_tokens: options.max_tokens.map(limit),
        timeout_ms: options.timeout_ms.map(limit),
        gates: options.gates.map(|gates| AgentAutonomousGateConfig {
          commands: gates.commands,
          max_retries: gates.max_retries,
          timeout_ms: gates.timeout_ms,
        }),
        subagent_keep_alive_ms: options.subagent_keep_alive_ms,
        ..AgentAutonomousConfig::default()
      },
    }),
  }
}

fn limit(limit: Limit) -> u64 {
  match limit {
    Limit::Unlimited => UNLIMITED_AUTONOMOUS_LIMIT,
    Limit::Value(value) => value,
  }
}

#[must_use]
pub fn format_autonomous_status(status: &AgentAutonomousStatus) -> String {
  let state = if status.enabled { "on" } else { "off" };
  let stop = status
    .last_stop
    .map_or_default(|stop| format!(" Last stop: {}.", stop.describe(status.budget.as_ref())));
  let continuations = if status.continuations_used == UNLIMITED_AUTONOMOUS_LIMIT {
    "unlimited".to_string()
  } else {
    grouped_count(status.continuations_used)
  };
  format!(
        "[autonomous-status: {state}]\n\nContinuations: {continuations}.{stop} Limits: /budget. Checks: /accept status."
    )
}

#[cfg(test)]
mod tests {
  use super::*;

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
}
