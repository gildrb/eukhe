use eukhe_core::orchestration::autonomous::config::AgentAutonomousConfig;

use crate::args::AutonomousConfig;

pub fn autonomous_runtime_config(config: &AutonomousConfig) -> AgentAutonomousConfig {
  AgentAutonomousConfig {
    enabled: Some(true),
    max_continuations: config.returns.map(u64::from),
    ..AgentAutonomousConfig::default()
  }
}
