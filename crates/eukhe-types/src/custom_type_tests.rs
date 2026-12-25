use super::CustomType;

#[test]
fn every_type_parses_from_its_own_string() {
  let types = [
    CustomType::AgentMessage,
    CustomType::AgentReply,
    CustomType::HeartbeatPrompt,
    CustomType::GoalContext,
    CustomType::IpythonStateRestored,
    CustomType::PythonSkillsUnavailable,
    CustomType::RlmChildFailure,
    CustomType::RlmChildTerminalNotice,
    CustomType::AsyncBashCompletion,
    CustomType::JobSettled,
    CustomType::CompactionOutcome,
    CustomType::RefinementOutcome,
    CustomType::ProviderRetryOutcome,
    CustomType::ModelPromptError,
    CustomType::KernelUnavailable,
    CustomType::SessionSlashCommand,
    CustomType::SessionSlashCommandResult,
    CustomType::WorkerRestartNotice,
    CustomType::OutputLimitNotice,
    CustomType::SpawnFailedNotice,
    CustomType::Other("autonomous_status".to_owned()),
  ];
  for custom_type in types {
    assert_eq!(CustomType::parse(custom_type.as_str()), custom_type);
  }
}
