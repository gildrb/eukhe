use eukhe_bend::rules::slash_args::{self, AutoArgs, AutoName, Limit};
use eukhe_types::budget::grouped_count;

use crate::orchestration::autonomous::config::{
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
  command(slash_args::auto_command(name, args))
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
  if let Limit::Value(value) = limit {
    value
  } else {
    UNLIMITED_AUTONOMOUS_LIMIT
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
#[path = "slash_command_args_tests.rs"]
mod tests;
