use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::lease::canonical_session_path;
use crate::rlm_ledger::{
  read_legacy_registry, read_rlm_subagent_display, LegacyRlmSubagentEntry, RlmLedgerEdge,
  RlmSpawnLedger,
};
use crate::session_store::{read_session_info, storage_session_path, SessionInfo};

/// Hydration metadata fields beyond the edge (prompt, model, node ids):
/// display-grade, never topology.
#[derive(Debug, Clone, Default)]
pub struct RlmChildMetadata {
  pub spawn_code: Option<String>,
  pub rlm_parent_node_id: Option<String>,
  pub parent_session_id: Option<String>,
}

/// One walk root: a saved or resident session file. Resident roots carry
/// their active session id (a passive child of a resident parent reports it
/// as `parentActiveSessionId`).
#[derive(Debug, Clone)]
pub struct RosterWalkRoot {
  pub session_file: PathBuf,
  pub active_session_id: Option<String>,
}

/// One walked passive child: the authoritative ledger edge plus the
/// display-grade session info and hydration metadata.
#[derive(Debug, Clone)]
pub struct PassiveRlmChild {
  pub edge: RlmLedgerEdge,
  pub info: SessionInfo,
  pub metadata: RlmChildMetadata,
  /// Set when the child's direct parent is a resident root (TS: a
  /// chain of length one rooted at a resident parent).
  pub parent_active_session_id: Option<String>,
}

/// Walk every non-resident child reachable from the roots. A ledger read
/// error propagates (the caller decides between failing the command and
/// degrading); unreadable child files are skipped row-less, never fatal.
pub fn walk_passive_rlm_children(
  ledger: &RlmSpawnLedger,
  roots: &[RosterWalkRoot],
) -> anyhow::Result<Vec<PassiveRlmChild>> {
  walk_passive_rlm_children_with(ledger, roots, || true, read_session_info)
}

/// The catalog's cancellable blocking walk. A cancelled walk returns no
/// authoritative result; its caller checks cancellation before publishing.
pub(crate) fn walk_passive_rlm_children_with(
  ledger: &RlmSpawnLedger,
  roots: &[RosterWalkRoot],
  mut keep_reading: impl FnMut() -> bool,
  mut read_info: impl FnMut(&Path) -> Option<SessionInfo>,
) -> anyhow::Result<Vec<PassiveRlmChild>> {
  if !keep_reading() {
    return Ok(Vec::new());
  }
  let edges = ledger.live_edges()?;
  let mut children_by_parent: HashMap<PathBuf, Vec<&RlmLedgerEdge>> = HashMap::new();
  for edge in &edges {
    children_by_parent
      .entry(session_family_key(Path::new(&edge.parent)))
      .or_default()
      .push(edge);
  }
  let resident_paths: HashMap<PathBuf, String> = roots
    .iter()
    .filter_map(|root| {
      root
        .active_session_id
        .as_ref()
        .map(|id| (session_family_key(&root.session_file), id.clone()))
    })
    .collect();
  let mut visited: HashSet<PathBuf> = roots
    .iter()
    .map(|root| session_family_key(&root.session_file))
    .collect();
  // Roots in order (saved first, then residents); children are visited
  // in ledger order within each parent.
  let mut queue: Vec<PathBuf> = roots
    .iter()
    .map(|root| session_family_key(&root.session_file))
    .collect();
  let mut registry_cache: HashMap<PathBuf, HashMap<String, LegacyRlmSubagentEntry>> =
    HashMap::new();
  let mut walked = Vec::new();
  while let Some(parent) = queue.pop() {
    let Some(edges) = children_by_parent.get(&parent) else {
      continue;
    };
    for edge in edges.iter().copied() {
      if !keep_reading() {
        return Ok(walked);
      }
      let child = session_family_key(Path::new(&edge.child));
      if !visited.insert(child.clone()) {
        continue;
      }
      // A resident child contributes no passive row: its row comes
      // from the live registry, and it walks as its own root.
      if resident_paths.contains_key(&child) {
        queue.push(child);
        continue;
      }
      let Some(info) = read_info(Path::new(&edge.child)) else {
        continue;
      };
      if !keep_reading() {
        return Ok(walked);
      }
      let metadata = rlm_child_metadata(edge, &mut registry_cache);
      let parent_active_session_id = resident_paths
        .get(&session_family_key(Path::new(&edge.parent)))
        .cloned();
      walked.push(PassiveRlmChild {
        edge: edge.clone(),
        info,
        metadata,
        parent_active_session_id,
      });
      // Passive children are walk roots for their own children.
      queue.push(child);
    }
  }
  Ok(walked)
}

/// The walk identity of a session path: its canonical path, except that a
/// legacy `<id>.jsonl` whose durable storage `<id>/` exists (the first open
/// imported it) is that storage. Ledger edges keep naming the legacy file
/// they were written with, while the catalog and the registry name the
/// storage once it exists; both must key one family.
pub(crate) fn session_family_key(path: &Path) -> PathBuf {
  let canonical = canonical_session_path(path);
  if canonical
    .extension()
    .is_some_and(|extension| extension == "jsonl")
  {
    let storage = canonical.with_extension("");
    if storage.is_dir() {
      return storage;
    }
  }
  canonical
}

/// The deleted-descendant bucket keyed by family key: the ledger keys it
/// by each edge's parent path as written, a legacy `.jsonl` that names its
/// imported storage once the storage exists. Keys that meet sum.
pub(crate) fn bucket_by_family(
  bucket: HashMap<String, crate::session_usage::SessionUsageSummary>,
) -> HashMap<String, crate::session_usage::SessionUsageSummary> {
  let mut keyed: HashMap<String, crate::session_usage::SessionUsageSummary> = HashMap::new();
  for (parent, usage) in bucket {
    let key = session_family_key(Path::new(&parent))
      .to_string_lossy()
      .into_owned();
    let total = keyed
      .entry(key)
      .or_insert(crate::session_usage::SessionUsageSummary {
        input_tokens: 0,
        output_tokens: 0,
        cost: 0.0,
      });
    total.input_tokens = total.input_tokens.saturating_add(usage.input_tokens);
    total.output_tokens = total.output_tokens.saturating_add(usage.output_tokens);
    total.cost += usage.cost;
  }
  keyed
}

/// Lifecycle for an off-daemon session (TS `inactiveLifecycleForSession`):
/// explicit archived/crash markers stay archived, everything else is live
/// once a message exists, draft otherwise.
pub(crate) fn inactive_lifecycle(info: &SessionInfo) -> &'static str {
  match info.state.as_deref() {
    Some("archived" | "crash") => "archived",
    _ if info.message_count > 0 => "live",
    _ => "draft",
  }
}

/// Hydration metadata for one live ledger edge: the child's display file
/// first, then the parent's legacy registry for pre-ledger children (one
/// registry read per parent, cached for the walk). The edge itself is
/// always the topology authority. Mirrors TS `passiveRlmSubagentEntryForEdge`.
pub(crate) fn rlm_child_metadata(
  edge: &RlmLedgerEdge,
  registry_cache: &mut HashMap<PathBuf, HashMap<String, LegacyRlmSubagentEntry>>,
) -> RlmChildMetadata {
  if let Some(child_dir) = Path::new(&edge.child).parent() {
    if let Some(display) = read_rlm_subagent_display(child_dir) {
      if display.child_id == edge.child_id {
        return RlmChildMetadata {
          spawn_code: display.spawn_code,
          rlm_parent_node_id: display.rlm_parent_node_id,
          parent_session_id: None,
        };
      }
    }
  }
  let parent = Path::new(&edge.parent).to_path_buf();
  let registry = registry_cache
    .entry(parent)
    .or_insert_with(|| read_legacy_registry(Path::new(&edge.parent)));
  if let Some(entry) = registry.get(&edge.child_id) {
    RlmChildMetadata {
      spawn_code: entry.spawn_code.clone(),
      rlm_parent_node_id: entry.rlm_parent_node_id.clone(),
      parent_session_id: (!entry.parent_session_id.is_empty())
        .then(|| entry.parent_session_id.clone()),
    }
  } else {
    RlmChildMetadata::default()
  }
}

/// One passive child as a daemon list summary row (TS
/// `buildSessionListWithPassiveRlmSubagents`: the inactive-session summary
/// with the subagent identity fields merged in).
pub fn passive_child_summary(child: &PassiveRlmChild) -> Value {
  let PassiveRlmChild {
    edge,
    info,
    metadata,
    parent_active_session_id,
  } = child;
  let mut row = json!({
      "id": info.id,
      "lifecycle": inactive_lifecycle(info),
      "activity": "idle",
      "isSessionActive": false,
      "activeSessionId": info.id,
      "sessionId": info.id,
      "sessionFile": info.path.to_string_lossy(),
      "sessionName": info.name,
      "cwd": info.cwd,
      "isStreaming": false,
      "isCompacting": false,
      "attachedClients": 0,
      "messageCount": info.message_count,
      "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
      "created": info.created,
      "modified": info.modified,
      "lastActivityAt": info.modified,
      "firstMessage": info.first_message,
      "runtimeKind": "subagent",
      "parentSessionPath": storage_session_path(&edge.parent),
      "rlmDepth": edge.depth,
      "rlmChildId": edge.child_id,
      "rlmParentNodeId": metadata
          .rlm_parent_node_id
          .clone()
          .unwrap_or_else(|| edge.child_id.clone()),
  });
  let object = row.as_object_mut().expect("summary object");
  if let Some(parent_id) = parent_active_session_id {
    object.insert("parentActiveSessionId".to_string(), json!(parent_id));
  }
  if let Some(parent_session_id) = &metadata.parent_session_id {
    object.insert("parentSessionId".to_string(), json!(parent_session_id));
  }
  if let Some(spawn_code) = &metadata.spawn_code {
    object.insert("spawnCode".to_string(), json!(spawn_code));
  }
  if let Some(level) = &info.thinking_level {
    object.insert("thinkingLevel".to_string(), json!(level));
  }
  if let Some(usage) = &info.usage {
    object.insert("usage".to_string(), json!(usage));
  }
  row
}

/// The passive child as a saved-session catalog row: the ordinary session
/// info with the ledger edge as the topology authority (TS
/// `withPassiveRlmDescendantInfos`).
pub(crate) fn passive_child_info(child: PassiveRlmChild) -> SessionInfo {
  let mut info = child.info;
  info.parent_session_path = Some(storage_session_path(&child.edge.parent));
  info.rlm_depth = child.edge.depth;
  info
}

#[cfg(test)]
#[path = "rlm_roster_tests.rs"]
mod tests;
