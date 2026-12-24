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

fn activity_label<'a>(summary: &'a Value, options: &'a SessionActivityOptions) -> &'a str {
  let active = |key: &str| flag(summary, key);
  if let (Some(worker_state), Some(WorkerState::Other), None) = (
    field::<&str>(summary, "workerState"),
    field(summary, "workerState"),
    field::<&str>(summary, "statusLabel"),
  ) {
    return worker_state;
  }
  if active("isCompacting") {
    return "compacting";
  }
  if active("isRunningTools") {
    return "running tools";
  }
  if active("isStreaming") {
    return "thinking";
  }
  if active("isBashRunning") {
    return "running bash";
  }
  if active("hasRunningSubagents") {
    return "subagents running";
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
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn status_formula_matches_ts() {
    use AgentRosterStatus::*;
    let input = |resident, queued_child, busy| AgentStatusInput {
      resident,
      queued_child,
      busy,
    };
    assert_eq!(classify_agent_status(input(false, false, false)), Inactive);
    assert_eq!(classify_agent_status(input(false, true, false)), Running);
    assert_eq!(classify_agent_status(input(true, false, false)), Idle);
    assert_eq!(classify_agent_status(input(true, false, true)), Running);
    assert_eq!(classify_agent_status(input(true, true, false)), Running);
  }

  #[test]
  fn session_classification_reads_activity_and_active_turn() {
    let summary = json!({ "activeSessionId": "a1", "activity": "working" });
    assert_eq!(
      classify_summary_value(&summary, false),
      AgentRosterStatus::Running
    );
    let summary = json!({ "activeSessionId": "a1", "activity": "idle" });
    assert_eq!(
      classify_summary_value(&summary, false),
      AgentRosterStatus::Idle
    );
    let summary = json!({ "activeSessionId": "a1", "activity": "idle", "isSessionActive": true });
    assert_eq!(
      classify_summary_value(&summary, false),
      AgentRosterStatus::Running
    );
    let summary = json!({
        "activeSessionId": "a1",
        "activity": "working",
        "isSessionActive": false,
        "hasRunningSubagents": true,
    });
    assert_eq!(
      classify_summary_value(&summary, false),
      AgentRosterStatus::Running
    );
    let summary = json!({ "activity": "working" });
    assert_eq!(
      classify_summary_value(&summary, false),
      AgentRosterStatus::Inactive
    );
  }

  #[test]
  fn agent_ids_qualify_children_by_parent_key() {
    assert_eq!(
      roster_agent_id("s1", RuntimeKind::parse("top-level"), None, None),
      "s1"
    );
    assert_eq!(
      roster_agent_id(
        "s2",
        RuntimeKind::Subagent,
        Some("7"),
        Some("/x/sess.jsonl")
      ),
      "/x/sess.jsonl#7"
    );
    assert_eq!(
      roster_agent_id("s2", RuntimeKind::Subagent, Some("7"), Some("a1")),
      "a1#7"
    );
    assert_eq!(
      roster_agent_id("s2", RuntimeKind::Subagent, Some("7"), None),
      "7"
    );
  }

  #[test]
  fn agent_id_from_summary_wire_form() {
    let summary = json!({
        "sessionId": "s2",
        "runtimeKind": "subagent",
        "rlmChildId": "7",
        "parentActiveSessionId": "a1",
    });
    assert_eq!(roster_agent_id_for_summary(&summary), "a1#7");
    let summary = json!({
        "sessionId": "s2",
        "runtimeKind": "subagent",
        "rlmChildId": "7",
        "parentSessionPath": "/x/sess.jsonl",
        "parentActiveSessionId": "a1",
    });
    assert_eq!(roster_agent_id_for_summary(&summary), "/x/sess.jsonl#7");
  }

  fn activity_summary(overrides: Value) -> Value {
    let mut summary = json!({
        "id": "s",
        "lifecycle": "live",
        "activity": "idle",
        "isStreaming": false,
        "isCompacting": false,
    });
    match (&mut summary, overrides) {
      (Value::Object(base), Value::Object(over)) => {
        for (key, value) in over {
          base.insert(key, value);
        }
      }
      _ => panic!("summary fixtures must be objects"),
    }
    summary
  }

  #[test]
  fn summary_work_names_each_kind_of_reported_work() {
    let work = |overrides: Value| summary_work(&activity_summary(overrides));
    assert_eq!(
      [
        work(json!({})),
        work(json!({ "waitingOn": null, "retry": null })),
        work(json!({ "isCompacting": true, "activity": "working" })),
        work(json!({ "isBashRunning": true })),
        work(json!({ "isQuotaParked": true })),
        work(json!({ "retry": { "attempt": 1 } })),
        work(json!({ "isStreaming": true })),
        work(json!({ "isRunningTools": true })),
        work(json!({ "activity": "working" })),
        work(json!({ "hasRunningSubagents": true })),
        work(json!({ "waitingOn": { "jobs": 1 } })),
      ],
      [
        None,
        None,
        Some("a compaction"),
        Some("a shell command"),
        Some("a turn waiting out a usage limit"),
        Some("a turn retrying its provider"),
        Some("a turn"),
        Some("a turn"),
        Some("a turn"),
        Some("running subagents"),
        Some("background work"),
      ]
    );
  }

  #[test]
  fn activity_detail_branches_match_the_shared_wording() {
    let options = SessionActivityOptions {
      heartbeat_label: "heartbeat".to_string(),
      idle_label: String::new(),
    };
    let detail = |overrides: Value| session_activity_detail(&activity_summary(overrides), &options);
    assert_eq!(
      detail(json!({ "activity": "working", "isStreaming": true, "isRunningTools": true })),
      "running tools"
    );
    assert_eq!(
      detail(json!({ "activity": "working", "isStreaming": true })),
      "thinking"
    );
    assert_eq!(
      detail(json!({ "activity": "working", "isBashRunning": true })),
      "running bash"
    );
    assert_eq!(
      detail(json!({ "activity": "working", "isCompacting": true })),
      "compacting"
    );
    assert_eq!(
      detail(json!({ "activity": "working", "hasRunningSubagents": true })),
      "subagents running"
    );
    assert_eq!(
      detail(json!({ "activity": "working", "workerState": "starting" })),
      "starting"
    );
    assert_eq!(detail(json!({ "lifecycle": "archived" })), "archived");
    assert_eq!(
      detail(json!({ "runtimeKind": "subagent", "repliedSinceTask": true })),
      "replied"
    );
    assert_eq!(detail(json!({ "activity": "working" })), "working");
    assert_eq!(detail(json!({ "taskState": "error" })), "error");
    assert_eq!(detail(json!({ "taskState": "completed" })), "completed");
    assert_eq!(detail(json!({})), "");
  }

  #[test]
  fn activity_detail_labels_carry_the_surface_options() {
    let view = SessionActivityOptions {
      heartbeat_label: "heartbeat \u{b7} next 3m".to_string(),
      idle_label: "needs input".to_string(),
    };
    assert_eq!(
      session_activity_detail(
        &activity_summary(json!({ "hasActiveHeartbeat": true })),
        &view
      ),
      "heartbeat \u{b7} next 3m"
    );
    assert_eq!(
      session_activity_detail(&activity_summary(json!({})), &view),
      "needs input"
    );
    let table = SessionActivityOptions {
      heartbeat_label: "heartbeat".to_string(),
      idle_label: String::new(),
    };
    assert_eq!(
      session_activity_detail(
        &activity_summary(json!({ "hasActiveHeartbeat": true })),
        &table
      ),
      "heartbeat"
    );
    assert_eq!(
      session_activity_detail(&activity_summary(json!({})), &table),
      ""
    );
  }

  #[test]
  fn activity_detail_worker_state_waits_for_no_ledger_mark() {
    let options = SessionActivityOptions {
      heartbeat_label: "heartbeat".to_string(),
      idle_label: String::new(),
    };
    assert_eq!(
      session_activity_detail(
        &activity_summary(json!({ "workerState": "ready" })),
        &options
      ),
      ""
    );
    assert_eq!(
      session_activity_detail(
        &activity_summary(
          json!({ "statusLabel": "queued", "workerState": "starting", "activity": "working" })
        ),
        &options,
      ),
      "working"
    );
    assert_eq!(
      session_activity_detail(
        &activity_summary(json!({ "workerState": "recovering" })),
        &options
      ),
      "recovering"
    );
  }

  #[test]
  fn entry_round_trips_the_wire_shape() {
    let entry = AgentRosterEntry {
      agent_id: "s1".to_string(),
      queued_child: None,
      seeded_cwd: None,
      summary: json!({ "sessionId": "s1" }),
      status: AgentRosterStatus::Idle,
      status_label: None,
      last_heard_from_at: None,
      worker_id: Some("w1".to_string()),
      rest: JsonMap::default(),
    };
    let value = serde_json::to_value(&entry).unwrap();
    assert_eq!(value["agentId"], "s1");
    assert_eq!(value["status"], "idle");
    assert_eq!(value["workerId"], "w1");
    let back: AgentRosterEntry = serde_json::from_value(value).unwrap();
    assert_eq!(back, entry);
  }

  #[test]
  fn slim_summary_drops_view_only_fields() {
    let summary = json!({
        "sessionId": "s1",
        "streamingMessage": { "role": "assistant" },
        "sessionActions": { "queuedCount": 0 },
        "diagnostics": [],
    });
    let slim = slim_roster_summary(summary);
    assert_eq!(slim["sessionId"], "s1");
    assert!(slim.get("streamingMessage").is_none());
    assert!(slim.get("sessionActions").is_none());
    assert!(slim.get("diagnostics").is_none());
  }
}

#[cfg(test)]
mod runtime_kind_tests {
  use super::RuntimeKind;

  #[test]
  fn runtime_kind_round_trips_known_and_unknown_words() {
    let known = RuntimeKind::parse("subagent");
    assert_eq!(known, RuntimeKind::Subagent);
    assert_eq!(
      serde_json::to_string(&known).expect("serialize"),
      "\"subagent\""
    );
    let unknown = RuntimeKind::parse("cron-runner");
    assert_eq!(unknown, RuntimeKind::Other("cron-runner".to_owned()));
    assert_eq!(
      serde_json::to_string(&unknown).expect("serialize"),
      "\"cron-runner\""
    );
  }
}
