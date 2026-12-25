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
  // A queued child stays running even without a resident runtime.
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
  // An active turn marks running even when the activity label is idle.
  let summary = json!({ "activeSessionId": "a1", "activity": "idle", "isSessionActive": true });
  assert_eq!(
    classify_summary_value(&summary, false),
    AgentRosterStatus::Running
  );
  // Own turn done, subagents still running: the worker reports the
  // session as working, so it classifies running.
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
  // No active session id: not resident.
  let summary = json!({ "activity": "working" });
  assert_eq!(
    classify_summary_value(&summary, false),
    AgentRosterStatus::Inactive
  );
}

#[test]
fn agent_ids_qualify_children_by_parent_key() {
  // Top-level: session id.
  assert_eq!(
    roster_agent_id("s1", RuntimeKind::parse("top-level"), None, None),
    "s1"
  );
  // Subagent: parent path + child id.
  assert_eq!(
    roster_agent_id(
      "s2",
      RuntimeKind::Subagent,
      Some("7"),
      Some("/x/sess.jsonl")
    ),
    "/x/sess.jsonl#7"
  );
  // No-session parent: live parent id qualifies.
  assert_eq!(
    roster_agent_id("s2", RuntimeKind::Subagent, Some("7"), Some("a1")),
    "a1#7"
  );
  // No parent key at all: bare child id.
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
  // parentSessionPath wins over the live parent id.
  let summary = json!({
      "sessionId": "s2",
      "runtimeKind": "subagent",
      "rlmChildId": "7",
      "parentSessionPath": "/x/sess.jsonl",
      "parentActiveSessionId": "a1",
  });
  assert_eq!(roster_agent_id_for_summary(&summary), "/x/sess.jsonl#7");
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
