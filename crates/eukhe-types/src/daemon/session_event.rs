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
mod tests {
  use super::*;
  use crate::daemon::rt;

  #[test]
  fn lifecycle_and_message_events_roundtrip() {
    let assistant = r#"{"role":"assistant","content":[{"type":"text","text":"hi"}],"api":"a","provider":"p","model":"m","usage":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"totalTokens":0,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}},"stopReason":"stop","timestamp":1}"#;
    let result = r#"{"role":"toolResult","toolCallId":"c","toolName":"python","content":[{"type":"text","text":"1"}],"isError":false,"timestamp":2}"#;
    rt::<SessionEvent>(r#"{"type":"agent_start"}"#);
    rt::<SessionEvent>(&format!(
      r#"{{"type":"agent_end","messages":[{assistant}]}}"#
    ));
    rt::<SessionEvent>(r#"{"type":"turn_end","error":"boom"}"#);
    rt::<SessionEvent>(&format!(
      r#"{{"type":"turn_end","message":{assistant},"toolResults":[{result}]}}"#
    ));
    rt::<SessionEvent>(&format!(
      r#"{{"type":"message_start","message":{assistant},"assistantMessageEvent":{{"type":"start"}}}}"#
    ));
    rt::<SessionEvent>(&format!(
      r#"{{"type":"message_update","message":{assistant},"assistantMessageEvent":{{"type":"text_delta","delta":"hi"}}}}"#
    ));
    rt::<SessionEvent>(
      r#"{"type":"message_end","message":{"role":"user","content":"hi","timestamp":1}}"#,
    );
  }

  #[test]
  fn tool_retry_and_compaction_events_roundtrip() {
    rt::<SessionEvent>(
      r#"{"type":"tool_execution_end","toolCallId":"c","toolName":"python","result":{"content":[{"type":"text","text":"1"}],"details":null},"isError":false}"#,
    );
    rt::<SessionEvent>(
      r#"{"type":"auto_retry_start","attempt":1,"maxAttempts":3,"delayMs":200,"errorMessage":"e","reason":"backup","backupModel":"p/m"}"#,
    );
    rt::<SessionEvent>(
      r#"{"type":"auto_retry_start","attempt":1,"delayMs":200,"errorMessage":"e"}"#,
    );
    rt::<SessionEvent>(
      r#"{"type":"compaction_end","reason":"manual","result":{"summary":"s","firstKeptEntryId":"7","tokensBefore":10},"aborted":false,"willRetry":false,"customInstructions":"focus"}"#,
    );
    rt::<SessionEvent>(
      r#"{"type":"compaction_end","reason":"threshold","aborted":false,"willRetry":false,"errorMessage":"skipped","errorSeverity":"warning"}"#,
    );
    rt::<SessionEvent>(
      r#"{"type":"bash_end","exitCode":null,"cancelled":true,"output":"tail","omitted":{"bytes":10,"lines":2,"at":"start"},"artifact":"/tmp/out","transient":true,"runId":"r"}"#,
    );
  }

  #[test]
  fn unknown_effects_update_roundtrips() {
    rt::<SessionEvent>(
      r#"{"type":"unknown_effects_update","effects":[{"id":"tool:c1","kind":"tool","what":"bash: make deploy","at":1700000000000.5,"resolution":"ran"},{"id":"job:7","kind":"job","what":"cargo build","at":1700000000001.5}]}"#,
    );
  }

  #[test]
  fn ran_effect_events_roundtrip() {
    let effect = r#"{"id":"e1","key":"s1:c1:0","run":1,"kind":"shellStep","command":"git push","classes":["net"],"agent":"fix-tests","sessionId":"s2","atMs":5}"#;
    rt::<SessionEvent>(&format!(
      r#"{{"type":"ran_effects_update","effects":[{effect}]}}"#
    ));
    rt::<SessionEvent>(&format!(
      r#"{{"type":"run_report","ran":[{effect}],"unknown":[]}}"#
    ));
  }

  #[test]
  fn loop_update_roundtrips() {
    rt::<SessionEvent>(
      r#"{"type":"loop_update","loop":{"phase":{"state":"off"},"iteration":0,"prompt":"","failures":0}}"#,
    );
    rt::<SessionEvent>(
      r#"{"type":"loop_update","loop":{"phase":{"state":"judging"},"iteration":2,"remaining":8,"deadlineMs":90000,"condition":{"command":"test -f done","until":true},"prompt":"fix it","failures":1,"lastCheck":{"iteration":1,"evidence":{"kind":"exited","code":1}},"limit":{"kind":"iterations","iterations":10},"startedAtMs":5,"verdict":1,"message":"Loop mode enabled."}}"#,
    );
    rt::<SessionEvent>(
      r#"{"type":"loop_update","loop":{"phase":{"state":"ended","end":"out_of_time"},"iteration":4,"prompt":"fix it","failures":0,"limit":{"kind":"duration","durationMs":600000},"startedAtMs":5}}"#,
    );
  }
}
