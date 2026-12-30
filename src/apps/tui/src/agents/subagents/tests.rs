use super::*;
use serde_json::json;

fn entry(agent_id: &str, summary: &Value, status: &str) -> Value {
  json!({ "agentId": agent_id, "summary": summary, "status": status })
}

fn parent_summary(id: &str) -> Value {
  json!({
      "sessionId": id,
      "activeSessionId": format!("{id}-live"),
      "sessionFile": format!("/sessions/{id}.jsonl"),
      "runtimeKind": "top-level",
  })
}

fn child_summary(id: &str, parent_id: &str, runtime_kind: &str) -> Value {
  json!({
      "sessionId": id,
      "activeSessionId": format!("{id}-live"),
      "sessionFile": format!("/sessions/{id}.jsonl"),
      "runtimeKind": runtime_kind,
      "parentActiveSessionId": format!("{parent_id}-live"),
      "parentSessionId": parent_id,
      "parentSessionPath": format!("/sessions/{parent_id}.jsonl"),
  })
}

#[test]
fn direct_and_deep_descendants_count() {
  let mut gc1_summary = child_summary("gc1", "c1", "subagent");
  gc1_summary["parentActiveSessionId"] = json!("c1-live");
  gc1_summary["parentSessionId"] = json!("c1");
  gc1_summary["parentSessionPath"] = json!("/sessions/c1.jsonl");
  let roster = vec![
    entry("parent", &parent_summary("p1"), "idle"),
    entry("c1", &child_summary("c1", "p1", "subagent"), "running"),
    entry("c2", &child_summary("c2", "p1", "subagent"), "idle"),
    entry("gc1", &gc1_summary, "inactive"),
    entry("other", &parent_summary("p2"), "running"),
  ];
  let counts = count_descendants(
    &roster,
    &SessionIdentity::new(
      Some("p1-live".to_string()),
      Some("p1".to_string()),
      Some("/sessions/p1.jsonl".to_string()),
    ),
  );
  assert_eq!(counts.total, 3);
  assert_eq!(counts.running, 1);
  assert_eq!(counts.running_direct, 1);
  assert_eq!(counts.running_nested, 0);
  assert_eq!(counts.idle, 1);
  assert_eq!(counts.inactive, 1);
}

/// The operator's `direct, nested` running pair: the one directly
/// running child counts direct, the two running grandchildren below
/// it count nested, and their sum stays the recursive running total.
#[test]
fn running_split_counts_direct_and_nested() {
  let mut roster = vec![
    entry("parent", &parent_summary("p1"), "idle"),
    entry("c1", &child_summary("c1", "p1", "subagent"), "running"),
    entry("c2", &child_summary("c2", "p1", "subagent"), "idle"),
  ];
  for name in ["gc1", "gc2"] {
    let grandchild = child_summary(name, "c1", "subagent");
    roster.push(entry(name, &grandchild, "running"));
  }
  let counts = count_descendants(
    &roster,
    &SessionIdentity::new(
      Some("p1-live".to_string()),
      Some("p1".to_string()),
      Some("/sessions/p1.jsonl".to_string()),
    ),
  );
  assert_eq!(counts.total, 4);
  assert_eq!(counts.running, 3);
  assert_eq!(counts.running_direct, 1);
  assert_eq!(counts.running_nested, 2);
  // The pair never double counts: 1 direct + 2 nested = 3 running,
  // the recursive total.
  assert_eq!(
    counts.running,
    counts.running_direct + counts.running_nested
  );
}

/// A running child whose model request waits for its provider's slot
/// counts queued; a generating or idle one does not.
#[test]
fn running_children_waiting_for_admission_count_queued() {
  let mut queued = child_summary("c1", "p1", "subagent");
  queued["admission"] = json!("queued");
  let mut generating = child_summary("c2", "p1", "subagent");
  generating["admission"] = json!("generating");
  let mut idle_queued = child_summary("c3", "p1", "subagent");
  idle_queued["admission"] = json!("queued");
  let roster = vec![
    entry("parent", &parent_summary("p1"), "idle"),
    entry("c1", &queued, "running"),
    entry("c2", &generating, "running"),
    entry("c3", &idle_queued, "idle"),
  ];
  assert_eq!(
    count_descendants(
      &roster,
      &SessionIdentity::new(
        Some("p1-live".to_string()),
        Some("p1".to_string()),
        Some("/sessions/p1.jsonl".to_string()),
      ),
    ),
    SubagentCounts {
      total: 3,
      running: 2,
      running_direct: 2,
      running_nested: 0,
      queued: 1,
      idle: 1,
      inactive: 0,
    }
  );
}

/// The title bills the same family rollup as the agents-view row:
/// the root's own spend plus every descendant's, recursively.
#[test]
fn family_cost_is_the_agents_view_row_rollup() {
  let summary = |id: &str, depth: u32, usage_cost: f64| {
    json!({
        "sessionId": id,
        "lifecycle": "live",
        "activeSessionId": format!("{id}-live"),
        "sessionFile": format!("/sessions/{id}.jsonl"),
        "runtimeKind": "top-level",
        "rlmDepth": depth,
        "usage": { "cost": usage_cost },
    })
  };
  let root = summary("root", 0, 1.75);
  let mut child = summary("child", 1, 0.30);
  child["runtimeKind"] = json!("subagent");
  child["rlmChildId"] = json!("child-a");
  child["parentActiveSessionId"] = json!("root-live");
  child["parentSessionId"] = json!("root");
  // The grandchild links by its durable session id alone (its
  // parent is no longer live), the shape a ledger-seeded row has.
  let mut grandchild = summary("grand", 2, 0.25);
  grandchild["runtimeKind"] = json!("subagent");
  grandchild["rlmChildId"] = json!("child-b");
  grandchild["parentSessionId"] = json!("child");
  grandchild["parentSessionPath"] = json!("/sessions/child.jsonl");
  let roster = vec![
    entry("root", &root, "idle"),
    entry("child", &child, "running"),
    entry("grand", &grandchild, "idle"),
  ];
  let identity = SessionIdentity::new(
    Some("root-live".to_string()),
    Some("root".to_string()),
    Some("/sessions/root.jsonl".to_string()),
  );
  assert_eq!(family_cost(&roster, &identity), Some(2.30));
  // The same number the agents view bills the root's row -- pinned
  // against the row itself, not a second copy of the formula.
  let records = crate::agents::agents_view_state::reconcile_unified_sessions(&roster, &[]);
  let rollups = crate::agents::agents_view_forest::compute_rollups(&records);
  let rows = crate::agents::agents_view_forest::build_rows(
    &records,
    None,
    &std::collections::HashSet::new(),
    &std::collections::HashSet::new(),
    &rollups,
    None,
  );
  let row = rows
    .iter()
    .find(|row| row.kind == crate::agents::agents_view_forest::RowKind::Agent)
    .expect("the root's agent row");
  assert_eq!(
    family_cost(&roster, &identity),
    Some(row.cost),
    "the title and the agents-view row agree"
  );
  // An identity the roster holds no record for renders nothing.
  assert_eq!(
    family_cost(
      &roster,
      &SessionIdentity::new(None, Some("missing".to_string()), None)
    ),
    None
  );
}

/// One top-level session summary bound to `parent` (the user-created
/// child's shape: no spawn ids, a depth-consistent parent binding).
fn top_level(id: &str, rlm_depth: u64, parent: &str, lifecycle: &str) -> Value {
  json!({
      "sessionId": id,
      "activeSessionId": format!("{id}-live"),
      "sessionFile": format!("/sessions/{id}.jsonl"),
      "runtimeKind": "top-level",
      "lifecycle": lifecycle,
      "rlmDepth": rlm_depth,
      "parentSessionPath": parent,
  })
}

/// The operator's 2026-09-28 ruling (agents and users are equal
/// collaborators): a live top-level session bound one level below
/// `parent` counts exactly like a spawned subagent; a same-depth fork
/// and a message-less draft never do.
#[test]
fn a_bound_session_counts_as_a_child_and_a_fork_or_draft_does_not() {
  let mut root = parent_summary("p1");
  root["rlmDepth"] = json!(0);
  let mut spawned = child_summary("c1", "p1", "subagent");
  spawned["rlmDepth"] = json!(1);
  let roster = vec![
    entry("p1", &root, "idle"),
    entry("c1", &spawned, "idle"),
    entry(
      "u1",
      &top_level("u1", 1, "/sessions/p1.jsonl", "live"),
      "running",
    ),
    entry(
      "u2",
      &top_level("u2", 2, "/sessions/c1.jsonl", "live"),
      "running",
    ),
    entry(
      "f1",
      &top_level("f1", 0, "/sessions/p1.jsonl", "live"),
      "running",
    ),
    entry(
      "d1",
      &top_level("d1", 1, "/sessions/p1.jsonl", "draft"),
      "idle",
    ),
  ];
  assert_eq!(
    count_descendants(
      &roster,
      &SessionIdentity::new(
        Some("p1-live".to_string()),
        Some("p1".to_string()),
        Some("/sessions/p1.jsonl".to_string()),
      ),
    ),
    SubagentCounts {
      total: 3,
      running: 2,
      running_direct: 1,
      running_nested: 1,
      queued: 0,
      idle: 1,
      inactive: 0,
    }
  );
}

#[test]
fn missing_status_falls_back_to_the_formula() {
  let roster = vec![json!({
      "agentId": "c1",
      "summary": {
          "sessionId": "c1",
          "activeSessionId": "c1-live",
          "runtimeKind": "subagent",
          "parentActiveSessionId": "p1-live",
          "activity": "working",
          "isSessionActive": true,
      }
  })];
  let counts = count_descendants(
    &roster,
    &SessionIdentity::new(Some("p1-live".to_string()), Some("p1".to_string()), None),
  );
  assert_eq!(counts.running, 1);
}
