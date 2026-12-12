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

crate::pi_ai::open_string_enum! {
    /// The type of one custom message.
    pub enum CustomType {
        /// Mail from another agent session.
        AgentMessage => "agent_message",
        /// An agent's answer to the user's `@name` message.
        AgentReply => "agent_reply",
        HeartbeatPrompt => "heartbeat_prompt",
        GoalContext => "goal_context",
        IpythonStateRestored => "ipython_state_restored",
        PythonSkillsUnavailable => "python_skills_unavailable",
        /// A child run failed (rows written before child reports became
        /// typed inputs).
        RlmChildFailure => "rlm_child_failure",
        /// A child run ended without a reply (rows written before child
        /// reports became typed inputs).
        RlmChildTerminalNotice => "rlm_child_terminal_notice",
        /// A detached kernel bash command finished.
        AsyncBashCompletion => "async_bash_completion",
        /// A detached python cell or bash script finished in the background.
        JobSettled => "job_settled",
        CompactionOutcome => "compaction_outcome",
        RefinementOutcome => "refinement_outcome",
        /// The one outcome row of a provider retry episode.
        ProviderRetryOutcome => "provider_retry_outcome",
        ModelPromptError => "model_prompt_error",
        /// The session's Python kernel cannot start: no `python` tool. No
        /// open writes this row any more (the client shows a notification,
        /// [`crate::kernel_notice`]); sessions stored with one keep it.
        KernelUnavailable => "kernel_unavailable",
        /// The echo of a session slash command.
        SessionSlashCommand => SESSION_SLASH_COMMAND_CUSTOM_TYPE,
        SessionSlashCommandResult => SESSION_SLASH_COMMAND_RESULT_CUSTOM_TYPE,
        /// The supervisor ended the turn: its worker stopped responding or
        /// crashed past the restart budget.
        WorkerRestartNotice => WORKER_RESTART_NOTICE_CUSTOM_TYPE,
        /// The answer above hit the output limit and is truncated.
        OutputLimitNotice => OUTPUT_LIMIT_NOTICE_CUSTOM_TYPE,
        /// A split or spawn the model asked for failed.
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
