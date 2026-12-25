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

/// One session event, tagged by `type`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
  tag = "type",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum SessionEvent {
  /// A run started.
  AgentStart,
  /// A run ended; `messages` are the messages it added, prompt included.
  AgentEnd {
    messages: Vec<AgentMessage>,
  },
  /// A turn (one model request and its tool calls) started.
  TurnStart,
  /// A turn ended: its terminal answer, else the error that failed it.
  TurnEnd {
    #[serde(flatten)]
    answer: Option<TurnAnswer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
  },
  /// The model request's server reported how far it got through the
  /// prompt (llama.cpp `llama-server`), before the first token.
  PromptProgress {
    progress: PromptProgress,
  },
  /// A message entered the transcript. A streamed assistant message
  /// carries the `start` update.
  MessageStart {
    message: AgentMessage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assistant_message_event: Option<StreamUpdate>,
  },
  /// The streaming assistant message changed: the whole partial plus the
  /// change.
  MessageUpdate {
    message: AgentMessage,
    assistant_message_event: StreamUpdate,
    /// The partial's output tokens so far (text, thinking, tool-call
    /// name and arguments), counted with its model's tokenizer; on the
    /// updates the worker recounted at (at most every 250 ms, and at
    /// each block end), absent on the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output_tokens: Option<u64>,
  },
  /// A message settled.
  MessageEnd {
    message: AgentMessage,
  },
  ToolExecutionStart {
    tool_call_id: String,
    tool_name: String,
    args: Value,
  },
  /// A running tool's output so far.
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
  /// A failed model request is retried after `delay_ms`. `max_attempts`
  /// is absent when the emitter does not know the retry policy.
  AutoRetryStart {
    attempt: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_attempts: Option<u64>,
    delay_ms: u64,
    error_message: String,
    #[serde(flatten)]
    failover: Option<Failover>,
  },
  /// A retry episode ended: recovered, or failed with `final_error`.
  AutoRetryEnd {
    success: bool,
    attempt: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    final_error: Option<String>,
    /// The primary model ("provider/model-id") a successful failover
    /// restored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    restored_model: Option<String>,
  },
  CompactionStart {
    reason: CompactionReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_instructions: Option<String>,
  },
  /// One streamed chunk of the summary a compaction is writing.
  CompactionSummaryDelta {
    delta: String,
  },
  /// A compaction settled: its result, or why it did not compact.
  CompactionEnd {
    reason: CompactionReason,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result: Option<CompactionResult>,
    aborted: bool,
    /// The failed request runs again on the compacted context.
    will_retry: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error_severity: Option<ErrorSeverity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_instructions: Option<String>,
  },
  /// The session display name changed (`None` cleared it).
  SessionInfoChanged {
    name: Option<String>,
  },
  /// The session's effective service tier changed.
  ServiceTierChanged {
    service_tier: ServiceTier,
  },
  /// The queue projection changed.
  SessionActionUpdate {
    actions: SessionActionSnapshot,
  },
  /// The session's ledger of steps a restart treated as not run changed
  /// (a step was noted or corrected): the whole ledger, oldest first.
  UnknownEffectsUpdate {
    effects: Vec<UnknownEffect>,
  },
  /// The root session's ledger of irreversible effects that ran changed
  /// (one recorded): the whole ledger, by id.
  RanEffectsUpdate {
    effects: Vec<RanEffect>,
  },
  /// A root run ended (after its `agent_end`): the irreversible effects
  /// that ran in it, in order, and the unknown effects it treated as not
  /// run. Never sent with both empty.
  RunReport {
    ran: Vec<RanEffect>,
    unknown: Vec<UnknownEffect>,
  },
  /// The session's `/loop` changed: its whole status.
  LoopUpdate {
    r#loop: LoopStatus,
  },
  /// The session's budget changed: set, added to, a reservation made or
  /// settled, an allotment lent to or returned by a child. `None`: the
  /// session has no budget.
  BudgetUpdate {
    budget: Option<BudgetReport>,
  },
  /// With limits off, a plan window's last reading passed the reserve
  /// line (`100 - budget.planReserve` % used): told once per window and
  /// reset. `text` is the notice in the daemon's local time; the run
  /// continues.
  PlanUsage {
    notice: crate::budget::PlanNotice,
    text: String,
  },
  /// A child's hand-back check started, still runs (one report per
  /// interval), or ended; `text` is its status line.
  CheckUpdate {
    check: super::agent_tree::CheckProgress,
    text: String,
  },
  /// The conversation's acceptance changed: its checks, a verdict, a
  /// claim, or the label of the result.
  AcceptanceUpdate {
    acceptance: AcceptanceState,
  },
  /// The chat memory summarized lines or merged its view.
  MemoryUpdate {
    update: MemoryUpdate,
  },
  /// A user shell command (`!command`) started.
  BashStart {
    command: String,
    exclude_from_context: bool,
    #[serde(flatten)]
    run: BashRun,
  },
  BashOutput {
    chunk: String,
  },
  /// A user shell command ended: its kept output, what the bound left
  /// out, and where the whole output is.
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
  /// A refinement applied; `result` is its `RefinementResult`.
  RefineComplete {
    result: Value,
  },
  RefineFailed {
    error: String,
  },
  /// The Python kernel sent an agent message after its cell settled.
  PythonSentAgentMessage {
    tool_call_id: String,
    message: Value,
  },
}

impl SessionEvent {
  /// The message a `message_*` event carries.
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

/// The terminal assistant message of a turn and the tool results after it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnAnswer {
  pub message: AgentMessage,
  pub tool_results: Vec<AgentMessage>,
}

/// The change one `message_update` applies to the streaming assistant
/// message. The deltas of one kind may arrive merged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamUpdate {
  Start,
  TextStart,
  TextDelta {
    delta: String,
  },
  TextEnd,
  ThinkingStart,
  ThinkingDelta {
    delta: String,
  },
  ThinkingEnd,
  ToolcallStart,
  ToolcallDelta {
    delta: String,
  },
  ToolcallEnd,
  /// The whole message was replaced.
  Message,
}

/// A tool's output: its content blocks and structured details.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolOutput {
  pub content: Vec<UserContentBlock>,
  pub details: Option<Value>,
}

/// A provider failover: the failed request re-routes to `backup_model`
/// ("provider/model-id") at once.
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
    /// Why a compaction runs.
    pub enum CompactionReason {
        /// The user asked (`/compact`, the `compact` command).
        Manual => "manual",
        /// The context crossed the compaction threshold.
        Threshold => "threshold",
        /// A request overflowed the context window.
        Overflow => "overflow",
    }
}

/// What a compaction produced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionResult {
  pub summary: String,
  /// The first entry the summary keeps after it (manual compactions).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub first_kept_entry_id: Option<String>,
  /// The context size before the compaction.
  pub tokens_before: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ErrorSeverity {
  Warning,
  Error,
}

/// The identity of one user shell run: a `transient` run belongs to a side
/// conversation and shows only in the pane of the client that started it
/// (`run_id`).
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
