use super::*;
use serde_json::json;

fn dir() -> std::path::PathBuf {
  let dir = std::env::temp_dir().join(format!("pa-ctc-{}", uuid::Uuid::new_v4()));
  std::fs::create_dir_all(&dir).unwrap();
  dir
}

fn registry() -> ModelRegistry {
  let root = dir();
  eukhe_core::providers::models::ModelRegistry::create(
    eukhe_core::providers::auth::AuthStorage::create(&root),
    root.join("models.json"),
  )
}

/// Write one child session file with a user row and an assistant row
/// carrying usage; returns the child dir.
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

/// A settled child loads from its session dir with real usage, the
/// prompt label, the terminal status, and the model (TS
/// `loadContextTreeChildFromDisk`).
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

  // An errored child renders as errored; an aborted one as cancelled.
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

/// A subagent's node carries its spend attributed to ITS model (the
/// operator's cost question: each subagent's row bills at the model
/// that served it): the child ran on claude-opus-4-6 while its file
/// also folds a grandchild's attributed usage onto its assistant row
/// — the load-time fold gives the row the aggregate (its own spend +
/// the grandchild's), and the by-model bucket subtracts the
/// attribution exactly like `ownUsage`, so the opus bucket holds only
/// the child's own spend ($0.065 = $0.088 aggregate - $0.023
/// grandchild).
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
  // The own/total split keeps the accounting reader's contract.
  assert_eq!(node["ownUsage"]["input"], json!(5000));
  assert_eq!(node["ownUsage"]["output"], json!(1000));
  assert_eq!(node["totalUsage"]["input"], json!(6000));
  assert_eq!(
    node["ownUsage"]["cost"]["total"].as_f64(),
    Some(0.088 - 0.023)
  );
  // The by-model breakdown attributes the child's own spend to the
  // model that served it, with the grandchild's attribution removed.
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
  // A file whose usage rows resolve to no model degrades to the
  // plain totals: no partial breakdown (an absent wire field).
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

/// The walk lists one session's `sub-*` dirs and skips the ids handed
/// in (TS `loadContextTreeChildrenFromDisk`'s `skipIds`).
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

/// Grandchildren load from the CHILD's own session id's tree (the port's
/// writer puts them in the sibling artifact tree, not nested inside the
/// child dir), and dirs without a readable session drop out.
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
  // A grandchild session under the child's own artifact tree, plus a
  // nested decoy dir inside the child dir that must NOT be walked.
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

/// A deleted grandchild stays hidden: the tombstone record keys by
/// the grandchild's parent session file (the child's own file), so
/// the recursion into the child's tree skips its deleted ids while
/// live grandchildren still load.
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

/// A child file with a ghost-parent gap still reports its real usage
/// and identity (the bridged accounting walk) — the corrupted files
/// real daemon sessions carry.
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
  // The identity survives the gap too: model, label, and status come
  // from the bridged branch.
  assert_eq!(node["label"], json!("after the gap"));
  assert_eq!(node["status"], json!("done"));
  assert_eq!(
    node["model"],
    json!({ "provider": "local-inference", "id": "internal/glm-5.3-fast" })
  );
  let _ = std::fs::remove_dir_all(&root);
}

/// The artifact tree root follows the agent dir (the writer's own
/// addressing).
#[test]
fn session_artifacts_dir_follows_the_agent_dir() {
  assert_eq!(
    session_artifacts_dir(Path::new("/agent")),
    Path::new("/agent/session-artifacts"),
  );
}
