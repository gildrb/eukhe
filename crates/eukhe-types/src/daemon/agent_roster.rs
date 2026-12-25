use crate::JsonMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentRosterStatus {
  Running,
  Idle,
  Inactive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentStatusInput {
  pub resident: bool,
  pub queued_child: bool,
  pub busy: bool,
}

#[must_use]
pub fn classify_agent_status(input: AgentStatusInput) -> AgentRosterStatus {
  if input.queued_child {
    return AgentRosterStatus::Running;
  }
  if !input.resident {
    return AgentRosterStatus::Inactive;
  }
  if input.busy {
    AgentRosterStatus::Running
  } else {
    AgentRosterStatus::Idle
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Activity {
  Working,
  #[serde(other)]
  Other,
}

crate::pi_ai::open_string_enum! {
    pub enum RuntimeKind {
        Subagent => "subagent",
    }
}

impl RuntimeKind {
  pub const TOP_LEVEL: Self = Self::Other(String::new());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Lifecycle {
  Archived,
  #[serde(other)]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum TaskState {
  Error,
  Completed,
  #[serde(other)]
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum WorkerState {
  Ready,
  #[serde(other)]
  Other,
}

fn field<'a, T: Deserialize<'a>>(summary: &'a Value, key: &str) -> Option<T> {
  summary
    .get(key)
    .and_then(|value| T::deserialize(value).ok())
}

fn flag(summary: &Value, key: &str) -> bool {
  summary.get(key).and_then(Value::as_bool) == Some(true)
}

#[must_use]
pub fn classify_summary_value(summary: &Value, queued_child: bool) -> AgentRosterStatus {
  let resident = summary
    .get("activeSessionId")
    .is_some_and(|id| !id.is_null() && id.as_str() != Some(""));
  let working = field(summary, "activity") == Some(Activity::Working);
  classify_agent_status(AgentStatusInput {
    resident,
    queued_child,
    busy: working || flag(summary, "isSessionActive"),
  })
}

#[must_use]
pub fn roster_agent_id(
  session_id: &str,
  runtime_kind: RuntimeKind,
  rlm_child_id: Option<&str>,
  parent_key: Option<&str>,
) -> String {
  match (runtime_kind, rlm_child_id, parent_key) {
    (RuntimeKind::Subagent, Some(child_id), Some(key)) if !key.is_empty() => {
      format!("{key}#{child_id}")
    }
    (RuntimeKind::Subagent, Some(child_id), _) => child_id.to_owned(),
    (RuntimeKind::Subagent, None, _) | (RuntimeKind::Other(_), _, _) => session_id.to_owned(),
  }
}

#[must_use]
pub fn roster_agent_id_for_summary(summary: &Value) -> String {
  let session_id = field(summary, "sessionId").unwrap_or_default();
  let runtime_kind = field(summary, "runtimeKind").unwrap_or(RuntimeKind::TOP_LEVEL);
  let non_empty = |key| field::<&str>(summary, key).filter(|text| !text.is_empty());
  let parent_key = non_empty("parentSessionPath").or_else(|| non_empty("parentActiveSessionId"));
  roster_agent_id(
    session_id,
    runtime_kind,
    field(summary, "rlmChildId"),
    parent_key,
  )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionActivityOptions {
  pub heartbeat_label: String,
  pub idle_label: String,
}

#[must_use]
pub fn session_activity_detail(summary: &Value, options: &SessionActivityOptions) -> String {
  activity_label(summary, options).to_owned()
}

const ACTIVITY_FLAGS: [(&str, &str); 5] = [
  ("isCompacting", "compacting"),
  ("isRunningTools", "running tools"),
  ("isStreaming", "thinking"),
  ("isBashRunning", "running bash"),
  ("hasRunningSubagents", "subagents running"),
];

fn activity_label<'a>(summary: &'a Value, options: &'a SessionActivityOptions) -> &'a str {
  let active = |key: &str| flag(summary, key);
  if let (Some(worker_state), Some(WorkerState::Other), None) = (
    field::<&str>(summary, "workerState"),
    field(summary, "workerState"),
    field::<&str>(summary, "statusLabel"),
  ) {
    return worker_state;
  }
  if let Some((_, label)) = ACTIVITY_FLAGS.iter().find(|(flag, _)| active(flag)) {
    return label;
  }
  if field(summary, "lifecycle") == Some(Lifecycle::Archived) {
    return "archived";
  }
  if active("hasActiveHeartbeat") {
    return &options.heartbeat_label;
  }
  if field(summary, "runtimeKind") == Some(RuntimeKind::Subagent) && active("repliedSinceTask") {
    return "replied";
  }
  if field(summary, "activity") == Some(Activity::Working) {
    return "working";
  }
  match field(summary, "taskState") {
    Some(TaskState::Error) => "error",
    Some(TaskState::Completed) => "completed",
    Some(TaskState::Other) | None => &options.idle_label,
  }
}

#[must_use]
pub fn summary_work(summary: &Value) -> Option<&'static str> {
  work_using(summary, || {
    field(summary, "activity") == Some(Activity::Working)
  })
}

#[must_use]
pub fn listed_session_work(summary: &Value) -> Option<&'static str> {
  summary_work(summary)
}

fn work_using(summary: &Value, working: impl FnOnce() -> bool) -> Option<&'static str> {
  let flag = |key: &str| flag(summary, key);
  let present = |key: &str| summary.get(key).is_some_and(|value| !value.is_null());
  if flag("isCompacting") {
    Some("a compaction")
  } else if flag("isBashRunning") {
    Some("a shell command")
  } else if flag("isQuotaParked") {
    Some("a turn waiting out a usage limit")
  } else if present("retry") {
    Some("a turn retrying its provider")
  } else if flag("isStreaming") || flag("isRunningTools") || working() {
    Some("a turn")
  } else if flag("hasRunningSubagents") {
    Some("running subagents")
  } else if present("waitingOn") {
    Some("background work")
  } else {
    None
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRosterEntry {
  pub agent_id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub queued_child: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub seeded_cwd: Option<bool>,
  pub summary: Value,
  pub status: AgentRosterStatus,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub status_label: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_heard_from_at: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub worker_id: Option<String>,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[must_use]
pub fn slim_roster_summary(summary: Value) -> Value {
  let mut summary = summary;
  if let Value::Object(map) = &mut summary {
    map.remove("streamingMessage");
    map.remove("sessionActions");
    map.remove("diagnostics");
  }
  summary
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelAdmission {
  Queued,
  Generating,
}

#[must_use]
pub fn summary_admission(summary: &Value) -> Option<ModelAdmission> {
  summary
    .get("admission")
    .and_then(|admission| ModelAdmission::deserialize(admission).ok())
}

#[cfg(test)]
#[path = "agent_roster_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "agent_roster_runtime_kind_tests_tests.rs"]
mod runtime_kind_tests;
