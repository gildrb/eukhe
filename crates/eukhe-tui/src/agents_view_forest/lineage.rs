use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{AgentsViewScope, Rollup, SelectionKey};
use crate::agents_view_state::{summary_for_record, UnifiedRecord};
use crate::subagents::{depth_consistent_binding, is_subagent_summary, summary_parent_keys};

/// Both the record hierarchy and the displayed forest have at most one
/// parent per node. They differ in which links they admit (scope lifting,
/// forks, filters), not in how to walk them.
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

    /// Roots first, then breadth-first. Re-evaluate the bound as the
    /// queue grows so even deep chains fold before their parents when
    /// traversed in reverse. Cycles have no root and stay out of the walk.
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
fn record_parents(records: &[UnifiedRecord]) -> Vec<Option<usize>> {
    let by_key: HashMap<_, _> = records
        .iter()
        .enumerate()
        .flat_map(|(index, record)| record.aliases.iter().map(move |alias| (alias, index)))
        .collect();
    records
        .iter()
        .enumerate()
        .map(|(index, record)| {
            let mut keys = record.daemon.as_ref().map_or_default(summary_parent_keys);
            if let Some(path) = record
                .saved
                .as_ref()
                .and_then(|saved| super::summary::get_str(saved, "parentSessionPath"))
            {
                keys.push(format!("file:{path}"));
            }
            keys.iter()
                .find_map(|key| by_key.get(key).copied())
                .filter(|&parent| parent != index)
        })
        .collect()
}

/// The `parent` record's session file, live summary first, saved catalog
/// row second (both serve absolute paths; an empty string is absent -- a
/// `--no-session` worker's in-memory store publishes one, and every other
/// TUI accessor of the fact reads it the same way).
fn parent_record_file(parent: &UnifiedRecord) -> Option<&str> {
    record_field(
        parent,
        |daemon| super::summary::get_str(daemon, "sessionFile"),
        |saved| super::summary::get_str(saved, "path"),
    )
}

/// A malformed or absent daemon field falls back to the saved value.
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

/// Whether `parent` sits exactly one level above `child`'s live summary:
/// a spawned child's parent binding is depth-consistent (the parent is
/// one level up); a fork's source binding sits at the SAME depth and is
/// a sibling, never a parent.
fn depth_consistent_parent(daemon: &Value, parent: &UnifiedRecord) -> bool {
    depth_consistent_binding(daemon, parent_record_file(parent), record_depth(parent))
}

/// Whether `child` rolls up under `parent` (TS `isSubagentDescendantRecord`):
/// agent lineage only -- a branched/forked session links to its source but
/// is a sibling chat, so it never nests or double-books totals. Resident
/// children carry the subagent runtime kind; saved children go by depth.
/// A live `top-level` runtime counts too when its opened file carries a
/// spawn-consistent parent binding (the record index already links it).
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
        // The deleted-descendant bucket is read INDEPENDENTLY of the own
        // cost: an orchestrator parent with no own billable work (the
        // own-zero gate omits `usage` entirely) still bills its deleted
        // descendants' spend -- the bucket carried inside the own-cost
        // Option would drop with it. The roster row (daemon) is the
        // fresher writer between the two -- the same `daemon ?? saved`
        // precedence as the own cost below -- so the title (roster rows
        // only) and the agents view bill the same bucket.
        let deleted_descendants = record_cost(record, "deletedDescendantUsage");
        // Deleted subagents keep no row, and their spend is already
        // subtracted from the parent's own usage by the attribution
        // entries: without this term a deletion erases the money from
        // the subtree total (TS #2506's `computeRecursiveRollups`).
        let own_cost = record_cost(record, "usage") + deleted_descendants;
        // `descendants` starts at the deleted-descendant bucket: the
        // bucket is descendant spend, so the aggregate bills it even
        // though no live child row carries it (a nested child's own
        // bucket already rides that child's `cost`).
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

/// The record a scope key resolves to (TS `findScopeRecord`: active id
/// first, then session id).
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
    records.iter().position(|record| {
        summary_for_record(record)
            .get(field)
            .and_then(Value::as_str)
            == Some(value)
    })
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
            summary_for_record(&records[parent])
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
    let root = match key.active_session_id.as_deref() {
        Some(active) => find_record(records, "activeSessionId", Some(active)),
        None => find_record(records, "sessionId", key.session_id.as_deref()),
    };
    root.is_some_and(|root| record_parents(records).contains(&Some(root)))
}

/// The scope root's facts the scoped view renders and creates with:
/// `child_depth` is the root's `rlmDepth + 1` (TS `getAgentsViewDepth`) --
/// the view's depth label and the depth a session created in this scope
/// runs at; `session_file` is the root's file exactly as the forest links
/// children to it ([`parent_record_file`]); `cwd` is the root's directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScopeRoot {
    pub(crate) child_depth: u32,
    pub(crate) session_file: Option<String>,
    pub(crate) cwd: Option<String>,
}

/// Resolve the scope once: the visible subtree and its creation metadata
/// must describe the same root.
pub(crate) fn resolve_scope(
    records: &[UnifiedRecord],
    scope: &AgentsViewScope,
) -> Option<(ScopeRoot, Vec<UnifiedRecord>)> {
    let root = scope_root_index(records, scope)?;
    let scoped = subtree(records, root);
    let summary = summary_for_record(&records[root]);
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
        cwd: super::summary::get_str(&summary, "cwd").map(str::to_string),
    };
    Some((metadata, scoped))
}
