use crate::JsonMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One status formula output (TS `AgentRosterStatus`). Surfaces adapt their
/// inputs and never reimplement the classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentRosterStatus {
  Running,
  Idle,
  Inactive,
}

/// The inputs to the status formula (TS `AgentStatusInput`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentStatusInput {
  /// A live runtime exists for the agent.
  pub resident: bool,
  /// An admitted child run whose session has not materialized yet.
  pub queued_child: bool,
  /// Actively working: streaming or running tools/bash.
  pub busy: bool,
}

/// The one status formula (TS `classifyAgentStatus`).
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

/// The `activity` of a wire summary; any other label is idle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Activity {
  Working,
  #[serde(other)]
  Other,
}

crate::pi_ai::open_string_enum! {
    /// The wire summary's runtime kind. Only subagents are children.
    pub enum RuntimeKind {
        Subagent => "subagent",
    }
}

impl RuntimeKind {
  /// The top-level kind (no `runtimeKind` on the wire).
  pub const TOP_LEVEL: Self = Self::Other(String::new());
}

/// The `lifecycle` of a wire summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Lifecycle {
  Archived,
  #[serde(other)]
  Other,
}

/// The `taskState` of a wire summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum TaskState {
  Error,
  Completed,
  #[serde(other)]
  Other,
}

/// The `workerState` of a wire summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum WorkerState {
  Ready,
  #[serde(other)]
  Other,
}

/// One summary field as `T`; absent, null or another shape is `None`.
fn field<'a, T: Deserialize<'a>>(summary: &'a Value, key: &str) -> Option<T> {
  summary
    .get(key)
    .and_then(|value| T::deserialize(value).ok())
}

/// One boolean summary field; absent or another shape is false.
fn flag(summary: &Value, key: &str) -> bool {
  summary.get(key).and_then(Value::as_bool) == Some(true)
}

/// Classify a summary in its wire (JSON) form: `Value` in, status out.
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

/// The roster agent id (TS `rosterAgentIdForSummary`): child ids are only
/// unique per parent, so the parent key (canonical session path, or the
/// live parent id for no-session parents) qualifies them daemon-wide;
/// top-level sessions key by session id. The caller passes the parent path
/// already canonicalized.
#[must_use]
pub fn roster_agent_id(
  session_id: &str,
  runtime_kind: RuntimeKind,
  rlm_child_id: Option<&str>,
  parent_key: Option<&str>,
) -> String {
  match (runtime_kind, rlm_child_id, parent_key) {
    // No-session parents have no path (and no ledger edge); their live
    // parent id still disambiguates.
    (RuntimeKind::Subagent, Some(child_id), Some(key)) if !key.is_empty() => {
      format!("{key}#{child_id}")
    }
    (RuntimeKind::Subagent, Some(child_id), _) => child_id.to_owned(),
    (RuntimeKind::Subagent, None, _) | (RuntimeKind::Other(_), _, _) => session_id.to_owned(),
  }
}

/// The roster agent id for a summary in its wire (JSON) form.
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

/// View-specific labels for the shared activity branch table below (TS
/// `SessionActivityOptions`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionActivityOptions {
  /// Label for a row with an armed heartbeat (the agents view adds a
  /// live countdown; a static table has no next-run timer).
  pub heartbeat_label: String,
  /// Fallback when no branch fires (the agents view says "needs input";
  /// the sessions table leaves the cell empty because its status column
  /// already says idle).
  pub idle_label: String,
}

/// The one activity branch table (TS `sessionActivityDetail`): what a
/// session is doing right now, read from the wire summary's runtime flags.
/// The agents view status label and the CLI sessions table activity column
/// both derive from it, so a state added here serves every surface. The
/// TS action branch (agents-view-only labels over `sessionActions`) rides
/// with that view's port; the roster rows this table reads carry an empty
/// action snapshot, so no branch is missing.
///
/// `statusLabel` and `lastHeardFromAt` stay with the caller: the agents
/// view returns them before delegating, the sessions table gives them
/// their own columns.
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

/// Classify wire-summary work using the shared priority chain: compaction,
/// shell command, quota wait, provider retry, turn, running subagents, then
/// background work (`waitingOn`). A missing field reports no work.
///
/// The caller supplies its activity dialect; evaluating it stays lazy until
/// the original turn branch.
#[must_use]
pub fn summary_work(summary: &Value) -> Option<&'static str> {
  work_using(summary, || {
    field(summary, "activity") == Some(Activity::Working)
  })
}

/// Classify work in an older daemon's plain-string session list.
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

/// One roster entry (TS `AgentRosterEntry`): the agent's slim session
/// summary with the supervisor's classification. `statusLabel` is set only
/// for exceptional states; viewers key label display on its presence.
/// `lastHeardFromAt` is when the supervisor last accepted a delta from the
/// row's worker (absent for a row no worker wrote yet).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRosterEntry {
  pub agent_id: String,
  /// `true` marks an admitted child run whose session has not
  /// materialized yet.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub queued_child: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub seeded_cwd: Option<bool>,
  /// The slim session summary (the wire summary without
  /// `streamingMessage`/`sessionActions`/`diagnostics`).
  pub summary: Value,
  pub status: AgentRosterStatus,
  /// `queued` / `recovering` / `failed` (TS `statusLabel`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub status_label: Option<String>,
  /// When the supervisor last heard from the row's worker (RFC 3339): a
  /// running agent whose stamp stops moving has gone quiet.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_heard_from_at: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub worker_id: Option<String>,
  #[serde(flatten)]
  pub rest: JsonMap,
}

/// The slim summary a worker reports for the roster (TS
/// `workerRosterEntryFromSummary`): the full summary minus the
/// streaming-message, session-actions, and diagnostics fields.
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

/// Where an agent's model request stands against its provider's
/// admission (`providerMaxInFlight`; an unlimited provider admits at
/// once): the summary's `admission` field, absent while the agent has no
/// model request waiting or in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelAdmission {
  /// Waiting for a free slot of the provider.
  Queued,
  /// Holding a slot: the request is out.
  Generating,
}

/// The `admission` field of a summary in its wire (JSON) form; `None` when
/// absent or unrecognized.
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
