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
