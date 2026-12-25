use std::sync::Arc;

use eukhe_chord::json::{JsonObject, JsonValue};
use serde::{Deserialize, Serialize};

use super::ids::{ConversationId, TaskId};
use super::json_serde::{option_object, present};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum TaskOwnership {
  Conversation,
  Task { task_id: TaskId },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum JoinPolicy {
  FailFast,
  AllSettled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskOptions {
  pub ownership: TaskOwnership,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub conversation_id: Option<ConversationId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub background: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub abandon_on_restart: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskAbortReason {
  Restart,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskOutcomeError {
  pub message: String,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    deserialize_with = "present"
  )]
  pub detail: Option<JsonValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum TaskOutcome<R = JsonValue> {
  Completed {
    result: R,
  },
  Failed {
    error: TaskOutcomeError,
    #[serde(
      default = "none",
      skip_serializing_if = "Option::is_none",
      deserialize_with = "present"
    )]
    result: Option<R>,
  },
  Aborted {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(
      default = "none",
      skip_serializing_if = "Option::is_none",
      deserialize_with = "present"
    )]
    result: Option<R>,
  },
  Orphaned {
    reason: String,
  },
  Faulted {
    error: TaskOutcomeError,
  },
}

fn none<R>() -> Option<R> {
  None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskOutcomeStatus {
  Completed,
  Failed,
  Aborted,
  Orphaned,
  Faulted,
}

impl<R> TaskOutcome<R> {
  #[must_use]
  pub fn status(&self) -> TaskOutcomeStatus {
    match self {
      Self::Completed { .. } => TaskOutcomeStatus::Completed,
      Self::Failed { .. } => TaskOutcomeStatus::Failed,
      Self::Aborted { .. } => TaskOutcomeStatus::Aborted,
      Self::Orphaned { .. } => TaskOutcomeStatus::Orphaned,
      Self::Faulted { .. } => TaskOutcomeStatus::Faulted,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum TaskState<S = JsonValue, R = JsonValue> {
  Pending {
    checkpoint: S,
  },
  Running {
    checkpoint: S,
  },
  Waiting {
    checkpoint: S,
    on: Vec<TaskId>,
    policy: JoinPolicy,
  },
  Completing {
    outcome: TaskOutcome<R>,
  },
  Terminal {
    outcome: TaskOutcome<R>,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
  Pending,
  Running,
  Waiting,
  Completing,
  Terminal,
}

impl<S, R> TaskState<S, R> {
  #[must_use]
  pub fn status(&self) -> TaskStatus {
    match self {
      Self::Pending { .. } => TaskStatus::Pending,
      Self::Running { .. } => TaskStatus::Running,
      Self::Waiting { .. } => TaskStatus::Waiting,
      Self::Completing { .. } => TaskStatus::Completing,
      Self::Terminal { .. } => TaskStatus::Terminal,
    }
  }

  #[must_use]
  pub fn checkpoint(&self) -> Option<&S> {
    match self {
      Self::Pending { checkpoint }
      | Self::Running { checkpoint }
      | Self::Waiting { checkpoint, .. } => Some(checkpoint),
      Self::Completing { .. } | Self::Terminal { .. } => None,
    }
  }

  #[must_use]
  pub fn outcome(&self) -> Option<&TaskOutcome<R>> {
    match self {
      Self::Completing { outcome } | Self::Terminal { outcome } => Some(outcome),
      Self::Pending { .. } | Self::Running { .. } | Self::Waiting { .. } => None,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRecord<I = JsonValue, S = JsonValue, R = JsonValue> {
  pub id: TaskId<R>,
  pub conversation_id: ConversationId,
  pub kind: String,
  pub version: u64,
  pub input: I,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub owner: Option<TaskId>,
  pub background: bool,
  pub abort_requested: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub abort_reason: Option<TaskAbortReason>,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub abandon_on_restart: bool,
  pub state: TaskState<S, R>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    with = "option_object"
  )]
  pub memos: Option<Arc<JsonObject>>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "eukhe_types::pi_ai::js_number::option::serialize"
  )]
  pub started_at: Option<f64>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "eukhe_types::pi_ai::js_number::option::serialize"
  )]
  pub ended_at: Option<f64>,
}

pub type AnyTaskRecord = TaskRecord<JsonValue, JsonValue, JsonValue>;
