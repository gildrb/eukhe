use serde::{Deserialize, Serialize};

crate::pi_ai::string_enum! {
    pub enum WorkflowSize {
        Small => "small",
        Medium => "medium",
        Large => "large",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowLimits {
  pub concurrency: u32,
}

impl WorkflowSize {
  #[must_use]
  pub fn limits(self) -> WorkflowLimits {
    match self {
      Self::Small => WorkflowLimits { concurrency: 3 },
      Self::Medium => WorkflowLimits { concurrency: 6 },
      Self::Large => WorkflowLimits { concurrency: 12 },
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum WorkflowRunState {
  Running,
  Done,
  Failed { error: String },
  Cancelled,
}

impl WorkflowRunState {
  #[must_use]
  pub fn is_terminal(&self) -> bool {
    matches!(self, Self::Done | Self::Failed { .. } | Self::Cancelled)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkflowPhaseState {
  Pending,
  Active,
  Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowPhase {
  pub title: String,
  pub state: WorkflowPhaseState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorkflowAgentStatus {
  Queued,
  Running,
  Done,
  Failed,
  Cancelled,
  Cached,
}

impl WorkflowAgentStatus {
  #[must_use]
  pub fn is_terminal(self) -> bool {
    matches!(
      self,
      Self::Done | Self::Failed | Self::Cancelled | Self::Cached
    )
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowAgent {
  pub ordinal: u32,
  pub label: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub phase: Option<String>,
  pub status: WorkflowAgentStatus,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub child_session_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowRunSnapshot {
  pub run_id: String,
  pub session_id: String,
  pub name: String,
  pub description: String,
  pub size: WorkflowSize,
  pub state: WorkflowRunState,
  pub phases: Vec<WorkflowPhase>,
  pub agents: Vec<WorkflowAgent>,
  pub spawned: u32,
  pub done: u32,
  pub failed: u32,
  pub concurrency: u32,
  pub logs: Vec<String>,
}

pub const WORKFLOW_LOG_TAIL: usize = 20;

#[cfg(test)]
#[path = "workflow_tests.rs"]
mod tests;
