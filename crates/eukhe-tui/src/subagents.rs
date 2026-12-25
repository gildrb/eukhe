use serde_json::Value;

use eukhe_types::daemon::agent_roster::{
  classify_summary_value, summary_admission, AgentRosterStatus, ModelAdmission,
};

/// One session's family-addressing identity (TS `AgentsViewScopeKey` plus
/// the file key): the keys its child rows reference it by.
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

  /// The keys this session is referenced by as a parent, in the one
  /// format `summary_parent_keys`/`summary_identity_keys` build (the
  /// same `active:`/`session:`/`file:` vocabulary the roster rows and
  /// the agents-view records speak).
  pub(crate) fn keys(&self) -> Vec<String> {
    self
      .identity_parts()
      .into_iter()
      .flatten()
      .map(SessionKey::encode)
      .collect()
  }

  /// The same keys, borrowed: the walk compares them without encoding.
  fn identity_parts(&self) -> SessionKeys<'_> {
    session_keys(
      self.active_session_id.as_deref(),
      self.session_id.as_deref(),
      self.session_file.as_deref(),
    )
  }
}

/// Live descendant counts of one session's subtree (TS
/// `SubagentSummaryCounts`), with the operator's 2026-09-25 running
/// split: `running_direct` counts the immediately-running children,
/// `running_nested` the further running descendants below them (their
/// sum is the recursive `running` total).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SubagentCounts {
  pub total: usize,
  pub running: usize,
  pub running_direct: usize,
  pub running_nested: usize,
  /// Running descendants whose model request waits for its provider's
  /// admission slot (summary `admission: queued`).
  pub queued: usize,
  pub idle: usize,
  pub inactive: usize,
}

/// One parent-reference key without its wire encoding: which field kind
/// it reads and the borrowed value it carries, so the roster walks build
/// no key strings per row.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
enum SessionKey<'a> {
  Active(&'a str),
  Session(&'a str),
  File(&'a str),
}

impl SessionKey<'_> {
  /// The `active:`/`session:`/`file:` wire form the owned key builders
  /// (`summary_parent_keys`, `summary_identity_keys`) encode.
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

/// The parent keys of one summary, borrowed from it.
fn summary_parent_parts(summary: &Value) -> SessionKeys<'_> {
  session_keys(
    get_str(summary, "parentActiveSessionId"),
    get_str(summary, "parentSessionId"),
    get_str(summary, "parentSessionPath"),
  )
}

/// The identity keys of one summary, borrowed from it.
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

/// The parent-reference keys of one summary (TS `getParentKeys`):
/// `active:<id>`, `session:<id>`, `file:<path>` over the parent fields.
pub(crate) fn summary_parent_keys(summary: &Value) -> Vec<String> {
  summary_parent_parts(summary)
    .into_iter()
    .flatten()
    .map(SessionKey::encode)
    .collect()
}

/// The keys a session is referenced by as a parent (TS `parentIdentityKeys`).
pub(crate) fn summary_identity_keys(summary: &Value) -> Vec<String> {
  summary_identity_parts(summary)
    .into_iter()
    .flatten()
    .map(SessionKey::encode)
    .collect()
}

/// Whether a summary is a spawned subagent (TS `isSubagentSummary`): the
/// runtime kind decides when present; summaries from daemons that predate
/// it still carry subagent linkage and never surface as top-level agents.
pub(crate) fn is_subagent_summary(summary: &Value) -> bool {
  if let Some(kind) = summary.get("runtimeKind").and_then(Value::as_str) {
    kind == "subagent"
  } else {
    [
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
    })
  }
}

/// Whether `child` carries a spawn-consistent parent binding to the
/// session whose file is `parent_file` at `parent_depth`: its
/// `parentSessionPath` names that file and it runs exactly one level
/// below it. A fork's source binding sits at the SAME depth and is a
/// sibling, never a parent. Any runtime counts, so a session a user
/// created under a parent (the scoped agents view's new action) is that
/// parent's child exactly like a spawned one.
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

/// Every row whose summary descends from `parent`, breadth-first over the
/// parent linkage, with each row's depth below `parent` (TS
/// `collectSubagentDescendantSummaries`): child rows link through their
/// parent keys, and each linked row extends the walk with its own
/// identity keys so deeper descendants stay reachable. The depth pairs
/// the direct/nested running counts (depth 1 = a direct child).
///
/// Operator ruling (2026-09-28, a deliberate TS divergence - "agents and
/// users should be seen as equal collaborators working on the same
/// project"): a LIVE top-level session with a depth-consistent parent
/// binding (the scoped agents view's new action) links exactly like a
/// spawned subagent, and linked rows extend the walk with themselves as
/// the binding owner. A same-depth binding is a fork (a sibling, never a
/// child); a message-less draft stays out of the walk, exactly as the
/// agents view hides it.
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
    // The copy ends the slice borrow before the extend below mutates
    // the queue; the key copies, no string builds.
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

/// The roster entries that descend from `parent`, with each entry's
/// depth below it (1 = a direct child).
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

/// Only an explicit classification. Views disagree on the fallback.
pub(crate) fn explicit_status(entry: &Value) -> Option<AgentRosterStatus> {
  use serde::Deserialize;

  AgentRosterStatus::deserialize(entry.get("status")?).ok()
}

/// The roster status of one entry (the supervisor's classification, with
/// the shared formula as the fallback: TS `rosterStatus ??
/// classifySessionRosterStatus`).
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

/// Count the live subagent descendants of one session (TS
/// `countRosterSubagentStatuses`: rows of any lifecycle count on the live
/// roster; callers that mix saved catalog rows filter their input). The
/// running split rides the descendant depths: depth 1 counts direct,
/// deeper counts nested -- the two addends the dock's single running
/// total sums (the operator's 2026-09-28 one-number readout).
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

/// The session's whole-family spend: the `compute_rollups` total the
/// agents view bills the session's row. `None` when the roster holds no
/// record for the session.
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
#[path = "subagents_tests.rs"]
mod tests;
