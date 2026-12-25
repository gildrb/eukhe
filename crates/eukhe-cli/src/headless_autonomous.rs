use eukhe_core::autonomous::AgentAutonomousConfig;

use crate::args::AutonomousConfig;

pub fn autonomous_runtime_config(config: &AutonomousConfig) -> AgentAutonomousConfig {
  AgentAutonomousConfig {
    enabled: Some(true),
    max_continuations: config.returns.map(u64::from),
    ..AgentAutonomousConfig::default()
  }
}

#[cfg(test)]
#[path = "headless_autonomous_tests.rs"]
mod tests;
