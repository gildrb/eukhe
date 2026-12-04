//! The custom message types a client renders with a dedicated row. A
//! custom message's `customType` string parses into [`CustomType`] once;
//! renderers match the enum, never the string.

use crate::slash_commands::{
    SESSION_SLASH_COMMAND_CUSTOM_TYPE, SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE,
};

/// The `customType` of the row a session shows when the supervisor ended
/// its turn: the worker stopped responding and was restarted, or it
/// crashed past the restart budget. Display-only, never model context.
pub const WORKER_RESTART_NOTICE_CUSTOM_TYPE: &str = "eukhe.worker_restart";

/// The `customType` of the row a session shows after an answer that hit
/// the output limit and was kept as it is: the answer is truncated.
/// Display-only, never model context.
pub const OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE: &str = "eukhe.output_limit";

/// The `customType` of the row a session shows when an `rlm.split` or
/// `rlm.spawn` its model asked for failed: the model read the error as
/// the tool's result, the user sees it here once. Display-only, never
/// model context.
pub const SPAWN_FAILED_NOTICE_CUSTOM_TYPE: &str = "eukhe.spawn_failed";

/// The type of one custom message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CustomType {
    /// Mail from another agent session.
    AgentMessage,
    /// An agent's answer to the user's `@name` message.
    AgentReply,
    HeartbeatPrompt,
    GoalContext,
    IpythonStateRestored,
    PythonSkillsUnavailable,
    /// A child run failed (rows written before child reports became
    /// typed inputs).
    RlmChildFailure,
    /// A child run ended without a reply (rows written before child
    /// reports became typed inputs).
    RlmChildTerminalNotice,
    /// A detached kernel bash command finished.
    AsyncBashCompletion,
    /// A detached python cell or bash script finished in the background.
    JobSettled,
    CompactionOutcome,
    RefinementOutcome,
    /// The one outcome row of a provider retry episode.
    ProviderRetryOutcome,
    ModelPromptError,
    /// The session's Python kernel cannot start: no `python` tool. No
    /// open writes this row any more (the client shows a notification,
    /// [`crate::kernel_notice`]); sessions stored with one keep it.
    KernelUnavailable,
    /// The echo of a session slash command.
    SessionSlashCommand,
    SessionSlashCommandResult,
    /// The supervisor ended the turn: its worker stopped responding or
    /// crashed past the restart budget.
    WorkerRestartNotice,
    /// The answer above hit the output limit and is truncated.
    OutputLimitNotice,
    /// A split or spawn the model asked for failed.
    SpawnFailedNotice,
    /// A type without a dedicated row.
    Other(String),
}

impl CustomType {
    /// The type named by a `customType` string.
    #[must_use]
    pub fn parse(custom_type: &str) -> Self {
        match custom_type {
            "agent_message" => Self::AgentMessage,
            "agent_reply" => Self::AgentReply,
            "heartbeat_prompt" => Self::HeartbeatPrompt,
            "goal_context" => Self::GoalContext,
            "ipython_state_restored" => Self::IpythonStateRestored,
            "python_skills_unavailable" => Self::PythonSkillsUnavailable,
            "rlm_child_failure" => Self::RlmChildFailure,
            "rlm_child_terminal_notice" => Self::RlmChildTerminalNotice,
            "async_bash_completion" => Self::AsyncBashCompletion,
            "job_settled" => Self::JobSettled,
            "compaction_outcome" => Self::CompactionOutcome,
            "refinement_outcome" => Self::RefinementOutcome,
            "provider_retry_outcome" => Self::ProviderRetryOutcome,
            "model_prompt_error" => Self::ModelPromptError,
            "kernel_unavailable" => Self::KernelUnavailable,
            SESSION_SLASH_COMMAND_CUSTOM_TYPE => Self::SessionSlashCommand,
            SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE => Self::SessionSlashCommandResult,
            WORKER_RESTART_NOTICE_CUSTOM_TYPE => Self::WorkerRestartNotice,
            OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE => Self::OutputLimitNotice,
            SPAWN_FAILED_NOTICE_CUSTOM_TYPE => Self::SpawnFailedNotice,
            other => Self::Other(other.to_owned()),
        }
    }

    /// The `customType` string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::AgentMessage => "agent_message",
            Self::AgentReply => "agent_reply",
            Self::HeartbeatPrompt => "heartbeat_prompt",
            Self::JobSettled => "job_settled",
            Self::GoalContext => "goal_context",
            Self::IpythonStateRestored => "ipython_state_restored",
            Self::PythonSkillsUnavailable => "python_skills_unavailable",
            Self::RlmChildFailure => "rlm_child_failure",
            Self::RlmChildTerminalNotice => "rlm_child_terminal_notice",
            Self::AsyncBashCompletion => "async_bash_completion",
            Self::CompactionOutcome => "compaction_outcome",
            Self::RefinementOutcome => "refinement_outcome",
            Self::ProviderRetryOutcome => "provider_retry_outcome",
            Self::ModelPromptError => "model_prompt_error",
            Self::KernelUnavailable => "kernel_unavailable",
            Self::SessionSlashCommand => SESSION_SLASH_COMMAND_CUSTOM_TYPE,
            Self::SessionSlashCommandResult => SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE,
            Self::WorkerRestartNotice => WORKER_RESTART_NOTICE_CUSTOM_TYPE,
            Self::OutputLimitNotice => OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE,
            Self::SpawnFailedNotice => SPAWN_FAILED_NOTICE_CUSTOM_TYPE,
            Self::Other(other) => other,
        }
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
