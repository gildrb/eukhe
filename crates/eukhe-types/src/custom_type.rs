use crate::slash_commands::{
  SESSION_SLASH_COMMAND_CUSTOM_TYPE, SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE,
};

pub const WORKER_RESTART_NOTICE_CUSTOM_TYPE: &str = "eukhe.worker_restart";

pub const OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE: &str = "eukhe.output_limit";

pub const SPAWN_FAILED_NOTICE_CUSTOM_TYPE: &str = "eukhe.spawn_failed";

crate::pi_ai::open_string_enum! {
    pub enum CustomType {
        AgentMessage => "agent_message",
        AgentReply => "agent_reply",
        HeartbeatPrompt => "heartbeat_prompt",
        GoalContext => "goal_context",
        IpythonStateRestored => "ipython_state_restored",
        PythonSkillsUnavailable => "python_skills_unavailable",
        RlmChildFailure => "rlm_child_failure",
        RlmChildTerminalNotice => "rlm_child_terminal_notice",
        AsyncBashCompletion => "async_bash_completion",
        JobSettled => "job_settled",
        CompactionOutcome => "compaction_outcome",
        RefinementOutcome => "refinement_outcome",
        ProviderRetryOutcome => "provider_retry_outcome",
        ModelPromptError => "model_prompt_error",
        KernelUnavailable => "kernel_unavailable",
        SessionSlashCommand => SESSION_SLASH_COMMAND_CUSTOM_TYPE,
        SessionSlashCommandResult => SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE,
        WorkerRestartNotice => WORKER_RESTART_NOTICE_CUSTOM_TYPE,
        OutputLimitNotice => OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE,
        SpawnFailedNotice => SPAWN_FAILED_NOTICE_CUSTOM_TYPE,
    }
}

#[cfg(test)]
mod tests {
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
}
