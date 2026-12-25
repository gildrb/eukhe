use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{AgentsViewScope, Rollup, SelectionKey};
use crate::agents_view_state::{alias_indices, parent_keys, UnifiedRecord};
use crate::subagents::{depth_consistent_binding, is_subagent_summary};

pub(super) struct Hierarchy {
  pub(super) parents: Vec<Option<usize>>,
  pub(super) children: Vec<Vec<usize>>,
}

impl Hierarchy {
  pub(super) fn new(parents: Vec<Option<usize>>) -> Self {
    let mut children = vec![Vec::new(); parents.len()];
    for (index, parent) in parents.iter().enumerate() {
      if let Some(parent) = parent {
        children[*parent].push(index);
      }
    }
    Self { parents, children }
  }

  pub(super) fn breadth_first(&self) -> Vec<usize> {
    let mut order = Vec::with_capacity(self.parents.len());
    order.extend((0..self.parents.len()).filter(|&i| self.parents[i].is_none()));
    self.walk(order)
  }

  fn walk(&self, mut order: Vec<usize>) -> Vec<usize> {
    let mut slot = 0;
    while slot < order.len() {
      order.extend_from_slice(&self.children[order[slot]]);
      slot += 1;
    }
    order
  }
}

/// TS `buildUnifiedSessionIndex`: aliases resolve in catalog order (last
/// writer wins). Try daemon keys first, then the saved parent path. A
/// self-reference stops lookup without creating an edge.
pub(crate) fn record_parents(records: &[UnifiedRecord]) -> Vec<Option<usize>> {
  let by_key = alias_indices(records);
  records
    .iter()
    .enumerate()
    .map(|(index, record)| {
      parent_keys(record)
        .iter()
        .find_map(|key| by_key.get(key.as_str()).copied())
        .filter(|&parent| parent != index)
    })
    .collect()
}

fn parent_record_file(parent: &UnifiedRecord) -> Option<&str> {
  record_field(
    parent,
    |daemon| super::summary::get_str(daemon, "sessionFile"),
    |saved| super::summary::get_str(saved, "path"),
  )
}

fn record_field<'a, T>(
  record: &'a UnifiedRecord,
  live: impl FnOnce(&'a Value) -> Option<T>,
  saved: impl FnOnce(&'a Value) -> Option<T>,
) -> Option<T> {
  record
    .daemon
    .as_ref()
    .and_then(live)
    .or_else(|| record.saved.as_ref().and_then(saved))
}

fn record_depth(record: &UnifiedRecord) -> Option<u64> {
  let depth = |summary: &Value| summary.get("rlmDepth").and_then(Value::as_u64);
  record_field(record, depth, depth)
}

fn record_cost(record: &UnifiedRecord, field: &str) -> f64 {
  let cost = |summary: &Value| {
    summary
      .get(field)
      .and_then(|usage| usage.get("cost"))
      .and_then(Value::as_f64)
  };
  record_field(record, cost, cost).unwrap_or(0.0)
}

fn depth_consistent_parent(daemon: &Value, parent: &UnifiedRecord) -> bool {
  depth_consistent_binding(daemon, parent_record_file(parent), record_depth(parent))
}

pub(super) fn is_subagent_descendant(child: &UnifiedRecord, parent: &UnifiedRecord) -> bool {
  if let Some(daemon) = &child.daemon {
    return is_subagent_summary(daemon) || depth_consistent_parent(daemon, parent);
  }
  record_depth(child).unwrap_or(0) > record_depth(parent).unwrap_or(0)
}

/// Roll costs and descendant counts over the whole hierarchy (TS
/// `computeRecursiveRollups`), keyed by record identity so filters never
/// change a row's totals.
#[must_use]
pub fn compute_rollups(records: &[UnifiedRecord]) -> HashMap<String, Rollup> {
  let index = Hierarchy::new(record_parents(records));
  let mut rollups = vec![Rollup::default(); records.len()];
  for &position in index.breadth_first().iter().rev() {
    let record = &records[position];
    let deleted_descendants = record_cost(record, "deletedDescendantUsage");
    let own_cost = record_cost(record, "usage") + deleted_descendants;
    let mut rollup = Rollup {
      cost: own_cost,
      descendants: deleted_descendants,
      descendant_count: 0,
    };
    for &child in &index.children[position] {
      if !is_subagent_descendant(&records[child], record) {
        continue;
      }
      rollup.cost += rollups[child].cost;
      rollup.descendants += rollups[child].cost;
      rollup.descendant_count += 1 + rollups[child].descendant_count;
    }
    rollups[position] = rollup;
  }
  records
    .iter()
    .enumerate()
    .map(|(position, record)| (record.identity.clone(), rollups[position]))
    .collect()
}

fn scope_root_index(records: &[UnifiedRecord], scope: &AgentsViewScope) -> Option<usize> {
  find_record(
    records,
    "activeSessionId",
    scope.active_session_id.as_deref(),
  )
  .or_else(|| find_record(records, "sessionId", scope.session_id.as_deref()))
}

fn find_record(records: &[UnifiedRecord], field: &str, value: Option<&str>) -> Option<usize> {
  let value = value?;
  records
    .iter()
    .position(|record| record.summary.get(field).and_then(Value::as_str) == Some(value))
}

/// Restrict records to the scoped root and every descendant (TS
/// `scopeToSessionSubtree`; the root itself is included -- row building
/// excludes it from the visible roots). `None` when the scope root is not
/// in the record set.
#[must_use]
pub fn scope_to_subtree(
  records: &[UnifiedRecord],
  scope: &AgentsViewScope,
) -> Option<Vec<UnifiedRecord>> {
  scope_root_index(records, scope).map(|root| subtree(records, root))
}

fn subtree(records: &[UnifiedRecord], root: usize) -> Vec<UnifiedRecord> {
  // Each node has at most one parent. Cutting the root's incoming edge
  // breaks any reachable cycle, so the ordinary forest walk visits once.
  let mut parents = record_parents(records);
  parents[root] = None;
  let order = Hierarchy::new(parents).walk(vec![root]);
  let mut retained = vec![false; records.len()];
  for position in order {
    retained[position] = true;
  }
  records
    .iter()
    .zip(retained)
    .filter(|(_, keep)| *keep)
    .map(|(record, _)| record.clone())
    .collect()
}

/// Session ids of the scope root's own ancestors, root-most first (TS
/// `getUnifiedSessionAncestorSessionIds`).
pub fn scope_ancestors(records: &[UnifiedRecord], scope: &AgentsViewScope) -> Vec<String> {
  let Some(mut current) = scope_root_index(records, scope) else {
    return Vec::new();
  };
  let parents = record_parents(records);
  let mut visited: HashSet<usize> = HashSet::new();
  let mut ancestors: Vec<String> = Vec::new();
  while let Some(parent) = parents[current] {
    if !visited.insert(parent) {
      break;
    }
    ancestors.push(
      records[parent]
        .summary
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string(),
    );
    current = parent;
  }
  ancestors.reverse();
  ancestors
}

/// Whether the session has direct children on the record set (TS
/// `hasUnifiedSessionChildren`).
#[must_use]
pub fn has_session_children(records: &[UnifiedRecord], key: &SelectionKey) -> bool {
  // Unlike scope lookup, a supplied active id never falls back to a
  // different runtime of the same session.
  let root = if let Some(active) = key.active_session_id.as_deref() {
    find_record(records, "activeSessionId", Some(active))
  } else {
    find_record(records, "sessionId", key.session_id.as_deref())
  };
  root.is_some_and(|root| record_parents(records).contains(&Some(root)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScopeRoot {
  pub(crate) child_depth: u32,
  pub(crate) session_file: Option<String>,
  pub(crate) cwd: Option<String>,
}

pub(crate) fn resolve_scope(
  records: &[UnifiedRecord],
  scope: &AgentsViewScope,
) -> Option<(ScopeRoot, Vec<UnifiedRecord>)> {
  let root = scope_root_index(records, scope)?;
  let scoped = subtree(records, root);
  let summary = &records[root].summary;
  // `rlmDepth` rides the wire as a u32 (the create check enforces
  // it); an out-of-range value falls back to the root's 0.
  let root_depth = summary
    .get("rlmDepth")
    .and_then(Value::as_u64)
    .and_then(|depth| u32::try_from(depth).ok())
    .unwrap_or(0);
  let metadata = ScopeRoot {
    child_depth: root_depth + 1,
    session_file: parent_record_file(&records[root]).map(str::to_string),
    cwd: super::summary::get_str(summary, "cwd").map(str::to_string),
  };
  Some((metadata, scoped))
}
