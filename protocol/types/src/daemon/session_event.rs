use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{MemoryUpdate, SessionActionSnapshot};
use crate::acceptance::AcceptanceState;
use crate::ai::{ServiceTier, UserContentBlock};
use crate::budget::BudgetReport;
use crate::effects::{RanEffect, UnknownEffect};
use crate::loop_mode::LoopStatus;
use crate::output::OmittedOutput;
use crate::pi_ai::PromptProgress;
use crate::session::AgentMessage;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
  tag = "type",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum SessionEvent {
  AgentStart,
  AgentEnd {
    messages: Vec<AgentMessage>,
  },
  TurnStart,
  TurnEnd {
    #[serde(flatten)]
    answer: Option<TurnAnswer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
  },
  PromptProgress {
    progress: PromptProgress,
  },
  MessageStart {
    message: AgentMessage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assistant_message_event: Option<StreamUpdate>,
  },
  MessageUpdate {
    message: AgentMessage,
    assistant_message_event: StreamUpdate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output_tokens: Option<u64>,
  },
  MessageEnd {
    message: AgentMessage,
  },
  ToolExecutionStart {
    tool_call_id: String,
    tool_name: String,
    args: Value,
  },
  ToolExecutionUpdate {
    tool_call_id: String,
    tool_name: String,
    args: Value,
    partial_result: ToolOutput,
  },
  ToolExecutionEnd {
    tool_call_id: String,
    tool_name: String,
    result: ToolOutput,
    is_error: bool,
  },
  AutoRetryStart {
    attempt: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_attempts: Option<u64>,
    delay_ms: u64,
    error_message: String,
    #[serde(flatten)]
    failover: Option<Failover>,
  },
  AutoRetryEnd {
    success: bool,
    attempt: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    final_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    restored_model: Option<String>,
  },
  CompactionStart {
    reason: CompactionReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_instructions: Option<String>,
  },
  CompactionSummaryDelta {
    delta: String,
  },
  CompactionEnd {
    reason: CompactionReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result: Option<CompactionResult>,
    aborted: bool,
    will_retry: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error_severity: Option<ErrorSeverity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_instructions: Option<String>,
  },
  SessionInfoChanged {
    name: Option<String>,
  },
  ServiceTierChanged {
    service_tier: ServiceTier,
  },
  SessionActionUpdate {
    actions: SessionActionSnapshot,
  },
  UnknownEffectsUpdate {
    effects: Vec<UnknownEffect>,
  },
  RanEffectsUpdate {
    effects: Vec<RanEffect>,
  },
  RunReport {
    ran: Vec<RanEffect>,
    unknown: Vec<UnknownEffect>,
  },
  LoopUpdate {
    r#loop: LoopStatus,
  },
  BudgetUpdate {
    budget: Option<BudgetReport>,
  },
  PlanUsage {
    notice: crate::budget::PlanNotice,
    text: String,
  },
  CheckUpdate {
    check: super::agent_tree::CheckProgress,
    text: String,
  },
  AcceptanceUpdate {
    acceptance: AcceptanceState,
  },
  MemoryUpdate {
    update: MemoryUpdate,
  },
  BashStart {
    command: String,
    exclude_from_context: bool,
    #[serde(flatten)]
    run: BashRun,
  },
  BashOutput {
    chunk: String,
  },
  BashEnd {
    exit_code: Option<i64>,
    cancelled: bool,
    output: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    omitted: Option<OmittedOutput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artifact: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error_message: Option<String>,
    #[serde(flatten)]
    run: BashRun,
  },
  RefineComplete {
    result: Value,
  },
  RefineFailed {
    error: String,
  },
  PythonSentAgentMessage {
    tool_call_id: String,
    message: Value,
  },
}

impl SessionEvent {
  #[must_use]
  pub fn message(&self) -> Option<&AgentMessage> {
    match self {
      Self::MessageStart { message, .. }
      | Self::MessageUpdate { message, .. }
      | Self::MessageEnd { message } => Some(message),
      Self::AgentStart
      | Self::AgentEnd { .. }
      | Self::TurnStart
      | Self::TurnEnd { .. }
      | Self::PromptProgress { .. }
      | Self::ToolExecutionStart { .. }
      | Self::ToolExecutionUpdate { .. }
      | Self::ToolExecutionEnd { .. }
      | Self::AutoRetryStart { .. }
      | Self::AutoRetryEnd { .. }
      | Self::CompactionStart { .. }
      | Self::CompactionSummaryDelta { .. }
      | Self::CompactionEnd { .. }
      | Self::SessionInfoChanged { .. }
      | Self::ServiceTierChanged { .. }
      | Self::SessionActionUpdate { .. }
      | Self::UnknownEffectsUpdate { .. }
      | Self::RanEffectsUpdate { .. }
      | Self::RunReport { .. }
      | Self::LoopUpdate { .. }
      | Self::BudgetUpdate { .. }
      | Self::PlanUsage { .. }
      | Self::CheckUpdate { .. }
      | Self::AcceptanceUpdate { .. }
      | Self::MemoryUpdate { .. }
      | Self::BashStart { .. }
      | Self::BashOutput { .. }
      | Self::BashEnd { .. }
      | Self::RefineComplete { .. }
      | Self::RefineFailed { .. }
      | Self::PythonSentAgentMessage { .. } => None,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnAnswer {
  pub message: AgentMessage,
  pub tool_results: Vec<AgentMessage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamUpdate {
  Start,
  TextStart,
  TextDelta { delta: String },
  TextEnd,
  ThinkingStart,
  ThinkingDelta { delta: String },
  ThinkingEnd,
  ToolcallStart,
  ToolcallDelta { delta: String },
  ToolcallEnd,
  Message,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolOutput {
  pub content: Vec<UserContentBlock>,
  pub details: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failover {
  pub reason: FailoverReason,
  pub backup_model: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FailoverReason {
  Backup,
}

crate::pi_ai::string_enum! {
    pub enum CompactionReason {
        Manual => "manual",
        Threshold => "threshold",
        Overflow => "overflow",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionResult {
  pub summary: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub first_kept_entry_id: Option<String>,
  pub tokens_before: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ErrorSeverity {
  Warning,
  Error,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BashRun {
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub transient: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub run_id: Option<String>,
}

#[cfg(test)]
#[path = "session_event_tests.rs"]
mod tests;
