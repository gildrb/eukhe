use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::input_origin::InputOrigin;
use crate::job::JobId;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
// Each flag is one field of the wire shape.
#[allow(clippy::struct_excessive_bools)]
pub struct SessionSummary {
  pub id: String,
  pub lifecycle: String,
  pub activity: String,
  pub is_session_active: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub has_registered_cron_job: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_activity_at: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub rlm_depth: Option<u32>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub active_session_id: Option<String>,
  pub session_id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub session_file: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub session_name: Option<String>,
  pub cwd: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thinking_level: Option<String>,
  pub is_streaming: bool,
  pub is_compacting: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub is_quota_parked: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub quota_park: Option<QuotaPark>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub current_tool: Option<CurrentTool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub retry: Option<RetryWait>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub context_usage: Option<Value>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub is_bash_running: Option<bool>,
  #[serde(default)]
  pub is_running_tools: bool,
  #[serde(default)]
  pub has_running_subagents: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub waiting_on: Option<WaitingOn>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub pending_child_reports: Option<u32>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub left: Option<Vec<String>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub left_error: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub admission: Option<super::agent_roster::ModelAdmission>,
  pub attached_clients: u32,
  pub message_count: u32,
  pub session_actions: SessionActionSnapshot,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub created: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub modified: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub first_message: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub note: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub parent_session_path: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub parent_active_session_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub parent_session_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub rlm_child_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tree_role: Option<super::agent_tree::TreeRole>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tree_scope: Option<Vec<String>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tree_path: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tree_status: Option<super::agent_tree::TreeStatus>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub usage: Option<Value>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub worker_state: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub worker_pid: Option<u32>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub roster_delta_sequence: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub worker_instance_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub model: Option<Value>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub model_fallback_message: Option<String>,
  #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
  pub accounts: std::collections::BTreeMap<String, String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub runtime_kind: Option<super::agent_roster::RuntimeKind>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub unfinished_action_count: Option<u32>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub anthropic_warning_shown: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub workers: Option<Vec<SessionWorker>>,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub is_paused: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorker {
  pub active_session_id: String,
  pub session_id: String,
  pub name: String,
  pub state: WorkerRunState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkerRunState {
  Running,
  Paused,
  Idle,
  Finished,
  Failed,
  Cancelled,
  Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaPark {
  pub resume_at: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub provider: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitingOn {
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub jobs: Vec<WaitingJob>,
  #[serde(default)]
  pub kernel_jobs: u32,
  #[serde(default)]
  pub subagents: u32,
  #[serde(default)]
  pub workflow_runs: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitingJob {
  pub id: JobId,
  #[serde(default)]
  pub kind: WaitingJobKind,
  pub label: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub started_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WaitingJobKind {
  Cell,
  Shell,
  #[default]
  #[serde(other)]
  Unknown,
}

impl WaitingOn {
  #[must_use]
  pub fn label(&self, separator: &str) -> String {
    self.compose_label(separator, None)
  }

  #[must_use]
  pub fn label_with_job_detail(&self, separator: &str, job_detail: &str) -> String {
    self.compose_label(separator, Some(job_detail))
  }

  fn compose_label(&self, separator: &str, job_detail: Option<&str>) -> String {
    let plural = |count: u32, one: &str, many: &str| {
      format!("{count} {}", if count == 1 { one } else { many })
    };
    let ids = self
      .jobs
      .iter()
      .map(|job| job.id.as_str())
      .collect::<Vec<_>>()
      .join(", ");
    let detail = job_detail.map_or_else(String::new, |detail| format!(" ({detail})"));
    let parts = [
      match self.jobs.len() {
        0 => None,
        1 => Some(format!("job {ids}{detail}")),
        _ => Some(format!("jobs {ids}{detail}")),
      },
      (self.kernel_jobs > 0).then(|| plural(self.kernel_jobs, "bash command", "bash commands")),
      (self.subagents > 0).then(|| plural(self.subagents, "subagent", "subagents")),
      (self.workflow_runs > 0).then(|| plural(self.workflow_runs, "workflow run", "workflow runs")),
    ];
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    format!("waiting on {}", parts.join(separator))
  }

  #[must_use]
  pub fn longest_running_job(&self) -> Option<&WaitingJob> {
    self
      .jobs
      .iter()
      .min_by_key(|job| job.started_at_ms.unwrap_or(u64::MAX))
  }
}

impl fmt::Display for WaitingOn {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.label(" · "))
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentTool {
  pub name: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub started_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetryWait {
  pub attempt: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub max_attempts: Option<u64>,
  pub retry_at: String,
  pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionActionSnapshot {
  pub queued_count: u32,
  pub steering: Vec<QueuedItem>,
  pub follow_ups: Vec<QueuedItem>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub active: Option<SessionActionActive>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedItem {
  pub text: String,
  pub origin: InputOrigin,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionActionActive {
  pub kind: String,
  pub phase: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
// Each flag is one field of the wire shape.
#[allow(clippy::struct_excessive_bools)]
pub struct AgentConnectionState {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub active_session_id: Option<String>,
  pub cwd: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub model: Option<Value>,
  pub thinking_level: String,
  pub service_tier: String,
  pub available_thinking_levels: Vec<String>,
  #[serde(default)]
  pub available_service_tiers: Vec<String>,
  pub is_streaming: bool,
  pub is_compacting: bool,
  pub is_bash_running: bool,
  pub retry_attempt: u32,
  pub steering_mode: String,
  pub follow_up_mode: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub session_file: Option<String>,
  pub session_id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub session_name: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub session_dir: Option<String>,
  #[serde(default)]
  pub leaf_id: Option<String>,
  pub auto_compaction_enabled: bool,
  pub message_count: u32,
  pub session_actions: SessionActionSnapshot,
  pub compaction_count: u32,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub unknown_effects: Vec<crate::effects::UnknownEffect>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub ran_effects: Vec<crate::effects::RanEffect>,
  #[serde(default)]
  pub r#loop: crate::loop_mode::LoopStatus,
  #[serde(default)]
  pub budget: Option<crate::budget::BudgetReport>,
  #[serde(default)]
  pub acceptance: Value,
  #[serde(default)]
  pub scoped_models: Vec<Value>,
  #[serde(default)]
  pub active_tool_names: Vec<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub context_usage: Option<Value>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub kernel_unavailable: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub run_limit_error: Option<String>,
}

#[cfg(test)]
#[path = "session_state_tests.rs"]
mod tests;
