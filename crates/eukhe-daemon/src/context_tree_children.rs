use crate::types::{compact_preview, content_parts, message_role, MessageRole};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use eukhe_core::models::ModelRegistry;
use eukhe_tokens::{ModelRef, Tokenizer};

use crate::session_stats::store_context_usage;
use crate::session_store::{EntryType, SessionFile};
use crate::state_getters::ContextMeter;

/// Label cap (TS `compactLabel`'s default).
const LABEL_MAX_CHARS: usize = 80;

/// User-deleted child ids keyed by the deleted child's parent session
/// file path (the RLM ledger's durable tombstones, canonicalized): every
/// level of the walk consults its own session's deletions.
pub type TombstonedChildren = HashMap<PathBuf, HashSet<String>>;

/// The artifact tree root every session's children live under
/// (`child_session_dir` writes `<agent-dir>/session-artifacts/<id>/...`).
pub const RLM_SESSION_ARTIFACTS_DIR: &str = "session-artifacts";

/// The artifact tree root path for one agent dir.
pub fn session_artifacts_dir(agent_dir: &Path) -> PathBuf {
  agent_dir.join(RLM_SESSION_ARTIFACTS_DIR)
}

/// A session and its ancestors on this path. A repeated id on a sibling
/// branch is independent; a repeated ancestor would recurse indefinitely.
pub(crate) struct ChildTree<'a> {
  root: &'a Path,
  session_id: &'a str,
  registry: &'a ModelRegistry,
  tombstones: &'a TombstonedChildren,
  parent: Option<&'a ChildTree<'a>>,
}

impl<'a> ChildTree<'a> {
  pub(crate) fn root(
    root: &'a Path,
    session_id: &'a str,
    registry: &'a ModelRegistry,
    tombstones: &'a TombstonedChildren,
  ) -> Self {
    Self {
      root,
      session_id,
      registry,
      tombstones,
      parent: None,
    }
  }

  pub(crate) fn children(&self, skip: impl Fn(&str) -> bool) -> Vec<Value> {
    let dir = self.root.join(self.session_id);
    paths_by_time(
      &dir,
      |entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        name.starts_with("sub-")
          && !skip(&name)
          && entry.file_type().is_ok_and(|kind| kind.is_dir())
      },
      std::convert::identity,
    )
    .filter_map(|path| self.child(&path))
    .collect()
  }

  pub(crate) fn child(&self, dir: &Path) -> Option<Value> {
    // Sibling JSONL files may not be sessions. Keep the newest readable one.
    let (id, deleted, mut node) = {
      let store = paths_by_time(
        dir,
        |entry| entry.file_name().to_string_lossy().ends_with(".jsonl"),
        std::cmp::Reverse,
      )
      .find_map(|file| SessionFile::open(&file).ok())?;
      if std::iter::successors(Some(self), |tree| tree.parent)
        .any(|tree| tree.session_id == store.session_id())
      {
        return None;
      }
      let node = child_node(
        &store,
        dir.file_name()?.to_string_lossy().as_ref(),
        self.registry,
      );
      let deleted = self
        .tombstones
        .get(&crate::lease::canonical_session_path(&store.path));
      (store.header.id, deleted, node)
    };
    let subtree = ChildTree {
      session_id: &id,
      parent: Some(self),
      ..*self
    };
    node["children"] =
      Value::Array(subtree.children(|id| deleted.is_some_and(|ids| ids.contains(id))));
    Some(node)
  }
}

/// Stable on ties: child directories oldest first, session files newest first.
fn paths_by_time<K: Ord + Copy>(
  dir: &Path,
  accept: impl Fn(&std::fs::DirEntry) -> bool,
  key: impl Fn(std::time::SystemTime) -> K,
) -> impl Iterator<Item = PathBuf> {
  let mut paths: Vec<_> = std::fs::read_dir(dir)
    .into_iter()
    .flatten()
    .filter_map(Result::ok)
    .filter(accept)
    .filter_map(|entry| Some((key(entry.metadata().ok()?.modified().ok()?), entry.path())))
    .collect();
  paths.sort_by_key(|(time, _)| *time);
  paths.into_iter().map(|(_, path)| path)
}

/// Identity and spend bridge lost parents. Context usage stays on the strict branch.
fn child_node(store: &SessionFile, id: &str, registry: &ModelRegistry) -> Value {
  let branch = store.branch_bridged();
  let usage =
    crate::state_getters::branch_usage(&branch, store.entries(), store.window_boundary_model());
  let label = branch
    .iter()
    .find_map(|entry| branch_user_label(entry))
    .filter(|label| !label.is_empty())
    .unwrap_or_else(|| "child agent".to_owned());
  let mut node = json!({ "id": id });
  node["label"] = Value::String(label);
  node["status"] = status_from_branch(&branch).into();
  node["ownUsage"] = usage.own;
  node["totalUsage"] = usage.total;
  node["children"] = Value::Array(Vec::new());
  if let Some(model) = branch
    .iter()
    .rev()
    .find(|row| row.type_ == EntryType::ModelChange)
  {
    let provider = model.fields["provider"].as_str().unwrap_or_default();
    let model_id = model.fields["modelId"].as_str().unwrap_or_default();
    node["model"] = json!({ "provider": provider, "id": model_id });
    let meter = registry
      .get_all()
      .find(|model| model.provider == provider && &*model.id == model_id)
      .filter(|model| model.context_window > 0)
      .map(|model| ContextMeter {
        window: model.context_window,
        tokenizer: Tokenizer::for_model(ModelRef {
          id: model_id,
          provider,
          api: model.api.as_str(),
        }),
      });
    if let Some(context) = store_context_usage(store, meter.as_ref()) {
      node["contextUsage"] = context;
    }
  }
  if let Some(by_model) = usage.by_model {
    node["ownUsageByModel"] = Value::Array(by_model);
  }
  node
}

/// The first user message's compacted text on the branch (TS
/// `readUserMessageText` + `compactLabel`).
fn branch_user_label(entry: &crate::session_store::SessionEntry) -> Option<String> {
  let message = &entry.fields["message"];
  if message_role(message) != Some(MessageRole::User) {
    return None;
  }
  let parts = content_parts(&message["content"])?;
  Some(compact_preview(parts, LABEL_MAX_CHARS))
}

/// The terminal status a persisted branch implies (TS `statusFromBranch`):
/// errored and aborted runs must not render as successful.
fn status_from_branch(branch: &[&crate::session_store::SessionEntry]) -> &'static str {
  let reason = branch
    .iter()
    .rev()
    .map(|row| &row.fields["message"])
    .find(|message| message_role(message) == Some(MessageRole::Assistant))
    .and_then(|message| message["stopReason"].as_str());
  match reason {
    Some("error") => "error",
    Some("aborted") => "cancelled",
    _ => "done",
  }
}

#[cfg(test)]
#[path = "context_tree_children_tests.rs"]
mod tests;
