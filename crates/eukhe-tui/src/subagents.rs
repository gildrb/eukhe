use serde_json::Value;

use eukhe_types::daemon::agent_roster::{
  classify_summary_value, summary_admission, AgentRosterStatus, ModelAdmission,
};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionIdentity {
  pub active_session_id: Option<String>,
  pub session_id: Option<String>,
  pub session_file: Option<String>,
}

impl SessionIdentity {
  #[must_use]
  pub fn new(
    active_session_id: Option<String>,
    session_id: Option<String>,
    session_file: Option<String>,
  ) -> Self {
    Self {
      active_session_id,
      session_id,
      session_file,
    }
  }

  pub(crate) fn keys(&self) -> Vec<String> {
    self
      .identity_parts()
      .into_iter()
      .flatten()
      .map(SessionKey::encode)
      .collect()
  }

  fn identity_parts(&self) -> SessionKeys<'_> {
    session_keys(
      self.active_session_id.as_deref(),
      self.session_id.as_deref(),
      self.session_file.as_deref(),
    )
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SubagentCounts {
  pub total: usize,
  pub running: usize,
  pub running_direct: usize,
  pub running_nested: usize,
  pub queued: usize,
  pub idle: usize,
  pub inactive: usize,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
enum SessionKey<'a> {
  Active(&'a str),
  Session(&'a str),
  File(&'a str),
}

impl SessionKey<'_> {
  fn encode(self) -> String {
    match self {
      SessionKey::Active(id) => format!("active:{id}"),
      SessionKey::Session(id) => format!("session:{id}"),
      SessionKey::File(path) => format!("file:{path}"),
    }
  }
}

type SessionKeys<'a> = [Option<SessionKey<'a>>; 3];

fn session_keys<'a>(
  active: Option<&'a str>,
  session: Option<&'a str>,
  file: Option<&'a str>,
) -> SessionKeys<'a> {
  [
    active.map(SessionKey::Active),
    session.map(SessionKey::Session),
    file.map(SessionKey::File),
  ]
}

fn summary_parent_parts(summary: &Value) -> SessionKeys<'_> {
  session_keys(
    get_str(summary, "parentActiveSessionId"),
    get_str(summary, "parentSessionId"),
    get_str(summary, "parentSessionPath"),
  )
}

fn summary_identity_parts(summary: &Value) -> SessionKeys<'_> {
  session_keys(
    get_str(summary, "activeSessionId"),
    get_str(summary, "sessionId"),
    get_str(summary, "sessionFile"),
  )
}

fn matches_identity(summary: &Value, keys: &SessionKeys<'_>) -> bool {
  summary_identity_parts(summary)
    .into_iter()
    .flatten()
    .any(|key| keys.contains(&Some(key)))
}

fn get_str<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
  value
    .get(field)
    .and_then(Value::as_str)
    .filter(|text| !text.is_empty())
}

pub(crate) fn summary_parent_keys(summary: &Value) -> Vec<String> {
  summary_parent_parts(summary)
    .into_iter()
    .flatten()
    .map(SessionKey::encode)
    .collect()
}

pub(crate) fn summary_identity_keys(summary: &Value) -> Vec<String> {
  summary_identity_parts(summary)
    .into_iter()
    .flatten()
    .map(SessionKey::encode)
    .collect()
}

pub(crate) fn is_subagent_summary(summary: &Value) -> bool {
  match summary.get("runtimeKind").and_then(Value::as_str) {
    Some(kind) => kind == "subagent",
    None => [
      "rlmChildId",
      "rlmParentNodeId",
      "parentActiveSessionId",
      "parentSessionId",
      "parentSessionPath",
    ]
    .iter()
    .any(|field| {
      summary
        .get(*field)
        .and_then(Value::as_str)
        .is_some_and(|value| !value.is_empty())
    }),
  }
}

pub(crate) fn depth_consistent_binding(
  child: &Value,
  parent_file: Option<&str>,
  parent_depth: Option<u64>,
) -> bool {
  let Some(depth) = child
    .get("rlmDepth")
    .and_then(Value::as_u64)
    .filter(|depth| *depth > 0)
  else {
    return false;
  };
  let Some(parent_path) = child
    .get("parentSessionPath")
    .and_then(Value::as_str)
    .filter(|path| !path.is_empty())
  else {
    return false;
  };
  parent_file == Some(parent_path) && parent_depth == Some(depth - 1)
}

#[must_use]
pub fn descendant_positions_with_depth<'a>(
  summaries: &[&'a Value],
  parent: &SessionIdentity,
) -> Vec<(usize, usize)> {
  let mut by_parent_key: std::collections::HashMap<SessionKey<'_>, Vec<usize>> =
    std::collections::HashMap::new();
  for (position, summary) in summaries.iter().enumerate() {
    for key in summary_parent_parts(summary).into_iter().flatten() {
      by_parent_key.entry(key).or_default().push(position);
    }
  }
  let root_keys = parent.identity_parts();
  let root_owner = summaries
    .iter()
    .copied()
    .find(|summary| matches_identity(summary, &root_keys));
  let mut queue: Vec<(SessionKey<'_>, usize, Option<&'a Value>)> = root_keys
    .into_iter()
    .flatten()
    .map(|key| (key, 0, root_owner))
    .collect();
  let mut positions: Vec<(usize, usize)> = Vec::new();
  let mut linked = vec![false; summaries.len()];
  let mut index = 0;
  while index < queue.len() {
    let (key, owner_depth, owner) = queue[index];
    for position in by_parent_key.get(&key).into_iter().flatten() {
      let candidate = summaries[*position];
      let links = is_subagent_summary(candidate)
        || (get_str(candidate, "lifecycle") == Some("live")
          && owner.is_some_and(|owner| {
            depth_consistent_binding(
              candidate,
              get_str(owner, "sessionFile"),
              owner.get("rlmDepth").and_then(Value::as_u64),
            )
          }));
      if links && !std::mem::replace(&mut linked[*position], true) {
        positions.push((*position, owner_depth + 1));
        queue.extend(
          summary_identity_parts(candidate)
            .into_iter()
            .flatten()
            .map(|key| (key, owner_depth + 1, Some(candidate))),
        );
      }
    }
    index += 1;
  }
  positions
}

#[must_use]
pub fn descendant_entries_with_depth<'a>(
  roster: &'a [Value],
  parent: &SessionIdentity,
) -> Vec<(&'a Value, usize)> {
  let (with_summaries, summaries): (Vec<_>, Vec<_>) = roster
    .iter()
    .filter_map(|entry| Some((entry, entry.get("summary")?)))
    .unzip();
  descendant_positions_with_depth(&summaries, parent)
    .into_iter()
    .map(|(position, depth)| (with_summaries[position], depth))
    .collect()
}

pub(crate) fn explicit_status(entry: &Value) -> Option<AgentRosterStatus> {
  use serde::Deserialize;

  AgentRosterStatus::deserialize(entry.get("status")?).ok()
}

#[must_use]
pub fn entry_status(entry: &Value) -> AgentRosterStatus {
  explicit_status(entry).unwrap_or_else(|| {
    entry
      .get("summary")
      .map_or(AgentRosterStatus::Idle, |summary| {
        classify_summary_value(
          summary,
          entry
            .get("queuedChild")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        )
      })
  })
}

#[must_use]
pub fn count_descendants(roster: &[Value], parent: &SessionIdentity) -> SubagentCounts {
  let mut counts = SubagentCounts::default();
  for (entry, depth) in descendant_entries_with_depth(roster, parent) {
    counts.total += 1;
    match entry_status(entry) {
      AgentRosterStatus::Running => {
        counts.running += 1;
        if depth == 1 {
          counts.running_direct += 1;
        } else {
          counts.running_nested += 1;
        }
        if entry.get("summary").and_then(summary_admission) == Some(ModelAdmission::Queued) {
          counts.queued += 1;
        }
      }
      AgentRosterStatus::Idle => counts.idle += 1,
      AgentRosterStatus::Inactive => counts.inactive += 1,
    }
  }
  counts
}

pub(crate) fn family_cost(roster: &[Value], session: &SessionIdentity) -> Option<f64> {
  let records = crate::agents_view_state::reconcile_unified_sessions(roster, &[]);
  let rollups = crate::agents_view_forest::compute_rollups(&records);
  let session_keys = session.identity_parts();
  records
    .iter()
    .find(|record| matches_identity(&record.summary, &session_keys))
    .and_then(|record| rollups.get(&record.identity))
    .map(|rollup| rollup.cost)
}

#[cfg(test)]
mod tests {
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
    assert_eq!(
      counts.running,
      counts.running_direct + counts.running_nested
    );
  }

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
    let records = crate::agents_view_state::reconcile_unified_sessions(&roster, &[]);
    let rollups = crate::agents_view_forest::compute_rollups(&records);
    let rows = crate::agents_view_forest::build_rows(
      &records,
      None,
      &std::collections::HashSet::new(),
      &std::collections::HashSet::new(),
      &rollups,
      None,
    );
    let row = rows
      .iter()
      .find(|row| row.kind == crate::agents_view_forest::RowKind::Agent)
      .expect("the root's agent row");
    assert_eq!(
      family_cost(&roster, &identity),
      Some(row.cost),
      "the title and the agents-view row agree"
    );
    assert_eq!(
      family_cost(
        &roster,
        &SessionIdentity::new(None, Some("missing".to_string()), None)
      ),
      None
    );
  }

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
}
