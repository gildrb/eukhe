use eukhe_core::autonomous::AgentAutonomousConfig;

use crate::args::AutonomousConfig;

/// The autonomous configuration of the CLI flags: on, with the checks'
/// return cap the removed `--autonomous-max-continuations` or
/// `--autonomous-gate-retries` asked.
pub fn autonomous_runtime_config(config: &AutonomousConfig) -> AgentAutonomousConfig {
  AgentAutonomousConfig {
    enabled: Some(true),
    max_continuations: config.returns.map(u64::from),
    ..AgentAutonomousConfig::default()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_flags_turn_the_run_on_with_their_return_cap() {
    assert_eq!(
      autonomous_runtime_config(&AutonomousConfig { returns: Some(2) }),
      AgentAutonomousConfig {
        enabled: Some(true),
        max_continuations: Some(2),
        ..AgentAutonomousConfig::default()
      }
    );
  }
}
