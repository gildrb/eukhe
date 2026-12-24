use crate::types::{compact_preview, content_parts, message_role, MessageRole};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use eukhe_core::models::ModelRegistry;
use eukhe_tokens::{ModelRef, Tokenizer};

use crate::session_stats::store_context_usage;
use crate::session_store::{EntryType, SessionFile};
use crate::state_getters::ContextMeter;

const LABEL_MAX_CHARS: usize = 80;

pub type TombstonedChildren = HashMap<PathBuf, HashSet<String>>;

pub const RLM_SESSION_ARTIFACTS_DIR: &str = "session-artifacts";

pub fn session_artifacts_dir(agent_dir: &Path) -> PathBuf {
  agent_dir.join(RLM_SESSION_ARTIFACTS_DIR)
}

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

fn branch_user_label(entry: &crate::session_store::SessionEntry) -> Option<String> {
  let message = &entry.fields["message"];
  if message_role(message) != Some(MessageRole::User) {
    return None;
  }
  let parts = content_parts(&message["content"])?;
  Some(compact_preview(parts, LABEL_MAX_CHARS))
}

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
mod tests {
  use super::*;
  use serde_json::json;

  fn dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pa-ctc-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
  }

  fn registry() -> ModelRegistry {
    let root = dir();
    eukhe_core::models::ModelRegistry::create(
      eukhe_core::auth::AuthStorage::create(&root),
      root.join("models.json"),
    )
  }

  fn write_child(parent_dir: &Path, name: &str, session_id: &str, stop: &str) -> PathBuf {
    let child_dir = parent_dir.join(name);
    std::fs::create_dir_all(&child_dir).unwrap();
    let lines = [
      json!({
          "type": "session", "version": 3, "id": session_id,
          "timestamp": "2026-09-22T00:00:00.000Z", "cwd": "/tmp",
      }),
      json!({
          "type": "model_change", "id": "c0", "parentId": null,
          "timestamp": "2026-09-22T00:00:00.500Z",
          "provider": "local-inference", "modelId": "internal/glm-5.3-fast",
      }),
      json!({
          "type": "message", "id": "c1", "parentId": "c0",
          "timestamp": "2026-09-22T00:00:01.000Z",
          "message": {"role": "user", "content": "  fix the   login bug  please "},
      }),
      json!({
          "type": "message", "id": "c2", "parentId": "c1",
          "timestamp": "2026-09-22T00:00:02.000Z",
          "message": {
              "role": "assistant",
              "content": [{ "type": "text", "text": "done" }],
              "provider": "local-inference", "model": "internal/glm-5.3-fast",
              "stopReason": stop,
              "usage": {
                  "input": 10, "output": 5, "cacheRead": 0, "cacheWrite": 0,
                  "totalTokens": 15,
                  "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
              },
          },
      }),
    ];
    let content = lines
      .iter()
      .map(std::string::ToString::to_string)
      .collect::<Vec<_>>()
      .join("\n");
    std::fs::write(child_dir.join(format!("{session_id}.jsonl")), content).unwrap();
    child_dir
  }

  #[test]
  fn disk_children_carry_usage_label_status_and_model() {
    let root = dir();
    let artifacts = root.join("session-artifacts");
    let parent = artifacts.join("01a0parent-0000");
    let child_dir = write_child(&parent, "sub-003f741a", "01a0child-0000", "stop");
    let node = ChildTree::root(
      &artifacts,
      "01a0parent-0000",
      &registry(),
      &TombstonedChildren::new(),
    )
    .child(&child_dir)
    .expect("node builds");
    assert_eq!(node["id"], json!("sub-003f741a"));
    assert_eq!(node["label"], json!("fix the login bug please"));
    assert_eq!(node["status"], json!("done"));
    assert_eq!(node["ownUsage"]["input"], json!(10));
    assert_eq!(node["ownUsage"]["totalTokens"], json!(15));
    assert_eq!(
      node["model"],
      json!({ "provider": "local-inference", "id": "internal/glm-5.3-fast" })
    );

    let errored = write_child(&parent, "sub-errored", "01a0child-0001", "error");
    let node = ChildTree::root(
      &artifacts,
      "01a0parent-0000",
      &registry(),
      &TombstonedChildren::new(),
    )
    .child(&errored)
    .expect("node builds");
    assert_eq!(node["status"], json!("error"));
    let aborted = write_child(&parent, "sub-aborted", "01a0child-0002", "aborted");
    let node = ChildTree::root(
      &artifacts,
      "01a0parent-0000",
      &registry(),
      &TombstonedChildren::new(),
    )
    .child(&aborted)
    .expect("node builds");
    assert_eq!(node["status"], json!("cancelled"));
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn disk_child_attributes_its_own_spend_to_its_model() {
    let root = dir();
    let artifacts = root.join("session-artifacts");
    let parent = artifacts.join("01a0parent-0000");
    let child_dir = parent.join("sub-opus-worker");
    std::fs::create_dir_all(&child_dir).unwrap();
    let own_usage = json!({
        "input": 5000, "output": 1000, "cacheRead": 0, "cacheWrite": 0,
        "totalTokens": 6100,
        "cost": {"input": 0.025, "output": 0.025, "cacheRead": 0,
                  "cacheWrite": 0, "total": 0.065},
    });
    let child_usage = json!({
        "input": 1000, "output": 200, "cacheRead": 0, "cacheWrite": 0,
        "totalTokens": 300,
        "cost": {"input": 0.01, "output": 0.01, "cacheRead": 0,
                  "cacheWrite": 0, "total": 0.023},
    });
    let aggregate_usage = json!({
        "input": 6000, "output": 1200, "cacheRead": 0, "cacheWrite": 0,
        "totalTokens": 6100,
        "cost": {"input": 0.035, "output": 0.035, "cacheRead": 0,
                  "cacheWrite": 0, "total": 0.088},
    });
    let lines = [
      json!({
          "type": "session", "version": 3, "id": "01a0child-opus",
          "timestamp": "2026-09-22T00:00:00.000Z", "cwd": "/tmp",
      }),
      json!({
          "type": "model_change", "id": "c0", "parentId": null,
          "timestamp": "2026-09-22T00:00:00.500Z",
          "provider": "anthropic", "modelId": "claude-opus-4-6",
      }),
      json!({
          "type": "message", "id": "c1", "parentId": "c0",
          "timestamp": "2026-09-22T00:00:01.000Z",
          "message": {"role": "user", "content": "port the audit trail"},
      }),
      json!({
          "type": "message", "id": "c2", "parentId": "c1",
          "timestamp": "2026-09-22T00:00:02.000Z",
          "message": {
              "role": "assistant",
              "content": [{ "type": "text", "text": "done" }],
              "provider": "anthropic", "model": "claude-opus-4-6",
              "stopReason": "stop", "usage": own_usage,
          },
      }),
      json!({
          "type": "child_usage_attributed", "id": "c3", "parentId": "c2",
          "timestamp": "2026-09-22T00:00:03.000Z",
          "targetId": "c2", "childUsage": child_usage,
          "aggregateUsage": aggregate_usage,
      }),
    ];
    let content = lines
      .iter()
      .map(std::string::ToString::to_string)
      .collect::<Vec<_>>()
      .join("\n");
    std::fs::write(child_dir.join("01a0child-opus.jsonl"), content).unwrap();
    let node = ChildTree::root(
      &artifacts,
      "01a0parent-0000",
      &registry(),
      &TombstonedChildren::new(),
    )
    .child(&child_dir)
    .expect("node builds");
    assert_eq!(
      node["model"],
      json!({ "provider": "anthropic", "id": "claude-opus-4-6" })
    );
    assert_eq!(node["ownUsage"]["input"], json!(5000));
    assert_eq!(node["ownUsage"]["output"], json!(1000));
    assert_eq!(node["totalUsage"]["input"], json!(6000));
    assert_eq!(
      node["ownUsage"]["cost"]["total"].as_f64(),
      Some(0.088 - 0.023)
    );
    let buckets = node["ownUsageByModel"]
      .as_array()
      .expect("the by-model breakdown is present");
    assert_eq!(buckets.len(), 1);
    assert_eq!(buckets[0]["provider"], json!("anthropic"));
    assert_eq!(buckets[0]["id"], json!("claude-opus-4-6"));
    assert_eq!(buckets[0]["ownUsage"]["input"], json!(5000));
    assert_eq!(buckets[0]["ownUsage"]["output"], json!(1000));
    assert_eq!(buckets[0]["ownUsage"]["totalTokens"], json!(5800));
    assert_eq!(
      buckets[0]["ownUsage"]["cost"]["total"].as_f64(),
      Some(0.088 - 0.023)
    );
    let modelless = parent.join("sub-modelless");
    std::fs::create_dir_all(&modelless).unwrap();
    let bare = [
      json!({
          "type": "session", "version": 3, "id": "01a0child-bare",
          "timestamp": "2026-09-22T00:00:00.000Z", "cwd": "/tmp",
      }),
      json!({
          "type": "message", "id": "b1", "parentId": null,
          "timestamp": "2026-09-22T00:00:01.000Z",
          "message": {"role": "user", "content": "hi"},
      }),
      json!({
          "type": "message", "id": "b2", "parentId": "b1",
          "timestamp": "2026-09-22T00:00:02.000Z",
          "message": {"role": "assistant",
                      "content": [{ "type": "text", "text": "x" }],
                      "stopReason": "stop", "usage": own_usage},
      }),
    ];
    let content = bare
      .iter()
      .map(std::string::ToString::to_string)
      .collect::<Vec<_>>()
      .join("\n");
    std::fs::write(modelless.join("01a0child-bare.jsonl"), content).unwrap();
    let node = ChildTree::root(
      &artifacts,
      "01a0parent-0000",
      &registry(),
      &TombstonedChildren::new(),
    )
    .child(&modelless)
    .expect("node builds");
    assert!(node.get("ownUsageByModel").is_none());
    assert!(node.get("model").is_none());
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn walk_lists_sub_dirs_and_skips_ids() {
    let root = dir();
    let artifacts = root.join("session-artifacts");
    let parent = artifacts.join("01a0parent-0000");
    write_child(&parent, "sub-a", "01a0child-a", "stop");
    write_child(&parent, "sub-b", "01a0child-b", "stop");
    std::fs::create_dir_all(parent.join("not-a-child")).unwrap();
    let registry = registry();
    let tombstones = TombstonedChildren::new();
    let tree = ChildTree::root(&artifacts, "01a0parent-0000", &registry, &tombstones);
    let nodes = tree.children(|_| false);
    assert_eq!(nodes.len(), 2, "non-sub dirs and empty dirs drop out");

    let nodes = tree.children(|id| id == "sub-a");
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["id"], json!("sub-b"));
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn cycles_stop_at_the_ancestor_without_hiding_siblings() {
    let root = tempfile::TempDir::new().unwrap();
    let artifacts = root.path();
    let parent = artifacts.join("parent");
    write_child(&parent, "sub-a", "child", "stop");
    write_child(&parent, "sub-b", "child", "stop");
    let child = artifacts.join("child");
    write_child(&child, "sub-back", "parent", "stop");
    write_child(&child, "sub-self", "child", "stop");
    write_child(&child, "sub-valid", "leaf", "stop");
    let nodes = ChildTree::root(artifacts, "parent", &registry(), &TombstonedChildren::new())
      .children(|_| false);
    let grandchildren: Vec<_> = nodes
      .iter()
      .map(|node| {
        node["children"]
          .as_array()
          .unwrap()
          .iter()
          .map(|child| child["id"].as_str().unwrap())
          .collect::<Vec<_>>()
      })
      .collect();
    assert_eq!(grandchildren, [["sub-valid"], ["sub-valid"]]);
  }

  #[test]
  fn grandchildren_load_from_the_childs_sibling_tree() {
    let root = dir();
    let artifacts = root.join("session-artifacts");
    let child_dir = write_child(
      &artifacts.join("01a0parent-0000"),
      "sub-parent",
      "01a0child-0000",
      "stop",
    );
    write_child(
      &artifacts.join("01a0child-0000"),
      "sub-grand",
      "01a0grand-0000",
      "stop",
    );
    std::fs::create_dir_all(child_dir.join("sub-nested-decoy")).unwrap();
    let node = ChildTree::root(
      &artifacts,
      "01a0parent-0000",
      &registry(),
      &TombstonedChildren::new(),
    )
    .child(&child_dir)
    .expect("node builds");
    let grandchildren = node["children"].as_array().expect("children");
    assert_eq!(grandchildren.len(), 1, "the decoy dir drops out");
    assert_eq!(grandchildren[0]["id"], json!("sub-grand"));
    assert_eq!(grandchildren[0]["ownUsage"]["totalTokens"], json!(15));
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn deleted_grandchildren_stay_hidden() {
    let root = dir();
    let artifacts = root.join("session-artifacts");
    let child_dir = write_child(
      &artifacts.join("01a0parent-0000"),
      "sub-parent",
      "01a0child-0000",
      "stop",
    );
    write_child(
      &artifacts.join("01a0child-0000"),
      "sub-alive",
      "01a0grand-0000",
      "stop",
    );
    write_child(
      &artifacts.join("01a0child-0000"),
      "sub-dead",
      "01a0grand-0001",
      "stop",
    );
    let mut tombstones = TombstonedChildren::new();
    tombstones
      .entry(crate::lease::canonical_session_path(
        &child_dir.join("01a0child-0000.jsonl"),
      ))
      .or_default()
      .insert("sub-dead".to_string());
    let node = ChildTree::root(&artifacts, "01a0parent-0000", &registry(), &tombstones)
      .child(&child_dir)
      .expect("node builds");
    let grandchildren = node["children"].as_array().expect("children");
    assert_eq!(
      grandchildren.len(),
      1,
      "the tombstoned grandchild drops out"
    );
    assert_eq!(grandchildren[0]["id"], json!("sub-alive"));
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn ghost_gapped_child_files_still_report_usage() {
    let root = dir();
    let artifacts = root.join("session-artifacts");
    let child_dir = artifacts.join("01a0parent-0000").join("sub-ghosty");
    std::fs::create_dir_all(&child_dir).unwrap();
    let lines = [
      json!({"type": "session", "version": 3, "id": "01a0child-0000", "timestamp": "2026-09-22T00:00:00.000Z", "cwd": "/tmp"}),
      json!({"type": "model_change", "id": "m0", "parentId": null, "timestamp": "2026-09-22T00:00:00.100Z", "provider": "local-inference", "modelId": "internal/glm-5.3-fast"}),
      json!({"type": "message", "id": "g1", "parentId": "m0", "timestamp": "2026-09-22T00:00:01.000Z", "message": {"role": "assistant", "content": [{ "type": "text", "text": "hi" }], "provider": "local-inference", "model": "internal/glm-5.3-fast", "usage": {"input": 7, "output": 2, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 9, "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0}}}}),
      json!({"type": "message", "id": "g2", "parentId": "8b5f0d21", "timestamp": "2026-09-22T00:00:02.000Z", "message": {"role": "user", "content": "after the gap"}}),
    ];
    let content = lines
      .iter()
      .map(std::string::ToString::to_string)
      .collect::<Vec<_>>()
      .join("\n");
    std::fs::write(child_dir.join("01a0child-0000.jsonl"), content).unwrap();
    let node = ChildTree::root(
      &artifacts,
      "01a0parent-0000",
      &registry(),
      &TombstonedChildren::new(),
    )
    .child(&child_dir)
    .expect("node builds");
    assert_eq!(node["ownUsage"]["input"], json!(7));
    assert_eq!(node["ownUsage"]["totalTokens"], json!(9));
    assert_eq!(node["label"], json!("after the gap"));
    assert_eq!(node["status"], json!("done"));
    assert_eq!(
      node["model"],
      json!({ "provider": "local-inference", "id": "internal/glm-5.3-fast" })
    );
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn session_artifacts_dir_follows_the_agent_dir() {
    assert_eq!(
      session_artifacts_dir(Path::new("/agent")),
      Path::new("/agent/session-artifacts"),
    );
  }
}
