use super::*;
use crate::rlm_ledger::{RlmLedgerDeleteReason, RlmSpawnInput};
use serde_json::json;
use std::fs;

fn temp_dir(name: &str) -> PathBuf {
  let dir = std::env::temp_dir().join(format!("pa-roster-{name}-{}", uuid::Uuid::new_v4()));
  fs::create_dir_all(&dir).unwrap();
  dir
}

fn write_session_with_thinking(path: &std::path::Path, id: &str, level: &str) {
  let content = format!(
            "{{\"type\":\"session\",\"version\":3,\"id\":\"{id}\",\"timestamp\":\"t\",\"cwd\":\"/x\"}}\n             {{\"type\":\"thinking_level_change\",\"id\":\"t1\",\"parentId\":null,\"timestamp\":\"t\",\"thinkingLevel\":\"{level}\"}}\n"
        );
  fs::write(path, content).unwrap();
}

/// The passive-child summary row carries the persisted thinking level:
/// a passivated subagent keeps rendering "model:level" in the agents
/// view, like its live counterpart.
#[test]
fn passive_child_summary_carries_the_persisted_thinking_level() {
  let dir = temp_dir("thinking");
  let child = dir.join("sub-tl.jsonl");
  write_session_with_thinking(&child, "sub-tl", "high");
  let info = read_session_info(&child).expect("child info");
  assert_eq!(info.thinking_level.as_deref(), Some("high"));
  let child_row = PassiveRlmChild {
    edge: RlmLedgerEdge {
      child_id: "sub-tl".to_string(),
      parent: "/live/root.jsonl".to_string(),
      child: child.to_string_lossy().to_string(),
      depth: 1,
      name: "worker-a".to_string(),
      deleted: None,
      deleted_usage: None,
    },
    info,
    metadata: RlmChildMetadata::default(),
    parent_active_session_id: None,
  };
  let summary = passive_child_summary(&child_row);
  assert_eq!(summary["thinkingLevel"], json!("high"));

  // A child file without a persisted level stays bare.
  let plain = dir.join("sub-plain.jsonl");
  write_session(&plain, "sub-plain", 0);
  let plain_info = read_session_info(&plain).expect("plain info");
  assert_eq!(plain_info.thinking_level, None);
  let plain_row = PassiveRlmChild {
    edge: RlmLedgerEdge {
      child_id: "sub-plain".to_string(),
      parent: "/live/root.jsonl".to_string(),
      child: plain.to_string_lossy().to_string(),
      depth: 1,
      name: "worker-b".to_string(),
      deleted: None,
      deleted_usage: None,
    },
    info: plain_info,
    metadata: RlmChildMetadata::default(),
    parent_active_session_id: None,
  };
  assert!(passive_child_summary(&plain_row)
    .get("thinkingLevel")
    .is_none());
}

/// The passive-child row carries the saved session's own-usage
/// summary: a passivated subagent's spend keeps rendering in the
/// `list --all` roster and parent rollups.
#[test]
fn passive_child_summary_carries_the_saved_usage_summary() {
  let dir = temp_dir("usage");
  let child = dir.join("sub-usage.jsonl");
  fs::write(
            &child,
            concat!(
                r#"{"type":"session","version":3,"id":"sub-usage","timestamp":"t","cwd":"/x"}"#,
                "\n",
                r#"{"type":"message","id":"m1","timestamp":"t","message":{"role":"assistant","content":"ok","usage":{"input":10,"output":2,"cacheRead":0,"cacheWrite":0,"totalTokens":12,"cost":{"input":0.0,"output":0.2,"cacheRead":0.0,"cacheWrite":0.0,"total":0.2}}}}"#,
                "\n",
            ),
        )
        .unwrap();
  let info = read_session_info(&child).expect("child info");
  let child_row = PassiveRlmChild {
    edge: RlmLedgerEdge {
      child_id: "sub-usage".to_string(),
      parent: "/live/root.jsonl".to_string(),
      child: child.to_string_lossy().to_string(),
      depth: 1,
      name: "worker-c".to_string(),
      deleted: None,
      deleted_usage: None,
    },
    info,
    metadata: RlmChildMetadata::default(),
    parent_active_session_id: None,
  };
  let summary = passive_child_summary(&child_row);
  assert_eq!(
    summary["usage"],
    json!({ "inputTokens": 10, "outputTokens": 2, "cost": 0.2 })
  );
}

fn write_session(path: &std::path::Path, id: &str, messages: usize) {
  let mut content = format!(
    "{{\"type\":\"session\",\"version\":3,\"id\":\"{id}\",\"timestamp\":\"t\",\"cwd\":\"/x\"}}\n"
  );
  for i in 0..messages {
    use std::fmt::Write;
    writeln!(content,
                "{{\"type\":\"message\",\"id\":\"m{i}\",\"timestamp\":\"t\",\"message\":{{\"role\":\"user\",\"content\":\"msg {i}\",\"timestamp\":{i}}}}}"
            ).expect("write to String");
  }
  fs::write(path, content).unwrap();
}

#[test]
fn walks_passive_children_from_saved_and_resident_roots() {
  let dir = temp_dir("walk");
  let sessions = dir.join("sessions");
  fs::create_dir_all(&sessions).unwrap();
  let parent = sessions.join("parent.jsonl");
  write_session(&parent, "p", 1);
  let child = dir.join("child.jsonl");
  write_session(&child, "c1", 2);
  let grandchild = dir.join("grandchild.jsonl");
  write_session(&grandchild, "c2", 1);
  let dead = dir.join("dead.jsonl");

  let ledger = RlmSpawnLedger::new(&dir, &sessions, |_| {});
  ledger
    .append_spawn(&RlmSpawnInput {
      child_id: "sub-1".into(),
      parent: parent.to_string_lossy().into(),
      child: child.to_string_lossy().into(),
      depth: 1,
      name: "w1".into(),
    })
    .unwrap();
  ledger
    .append_spawn(&RlmSpawnInput {
      child_id: "sub-2".into(),
      parent: child.to_string_lossy().into(),
      child: grandchild.to_string_lossy().into(),
      depth: 2,
      name: "w2".into(),
    })
    .unwrap();
  ledger
    .append_spawn(&RlmSpawnInput {
      child_id: "sub-3".into(),
      parent: parent.to_string_lossy().into(),
      child: dead.to_string_lossy().into(),
      depth: 1,
      name: "gone".into(),
    })
    .unwrap();
  // A deleted child tombstones out of the walk.
  ledger
    .append_delete(
      "sub-3",
      &dead.to_string_lossy(),
      RlmLedgerDeleteReason::User,
    )
    .unwrap();
  // A tombstoned edge whose child file exists still walks nothing.
  assert!(!dead.exists());

  let roots = vec![RosterWalkRoot {
    session_file: parent.clone(),
    active_session_id: None,
  }];
  let walked = walk_passive_rlm_children(&ledger, &roots).unwrap();
  assert_eq!(walked.len(), 2);
  assert_eq!(walked[0].edge.child_id, "sub-1");
  assert_eq!(walked[0].edge.depth, 1);
  assert_eq!(walked[1].edge.child_id, "sub-2");
  assert_eq!(walked[1].edge.depth, 2);

  // A resident child contributes no row but stays a walk root for
  // its own children; a resident parent keys parentActiveSessionId.
  let roots = vec![
    RosterWalkRoot {
      session_file: parent.clone(),
      active_session_id: None,
    },
    RosterWalkRoot {
      session_file: child.clone(),
      active_session_id: Some("act-1".into()),
    },
  ];
  let walked = walk_passive_rlm_children(&ledger, &roots).unwrap();
  assert_eq!(walked.len(), 1);
  assert_eq!(walked[0].edge.child_id, "sub-2");
  assert_eq!(walked[0].parent_active_session_id.as_deref(), Some("act-1"));

  // Saved children of the walk are not re-listed as passive rows.
  let roots = vec![
    RosterWalkRoot {
      session_file: parent,
      active_session_id: None,
    },
    RosterWalkRoot {
      session_file: child,
      active_session_id: None,
    },
  ];
  let walked = walk_passive_rlm_children(&ledger, &roots).unwrap();
  assert_eq!(walked.len(), 1);
  assert_eq!(walked[0].edge.child_id, "sub-2");
}

#[test]
fn passive_rows_carry_the_subagent_identity() {
  let dir = temp_dir("rows");
  let sessions = dir.join("sessions");
  fs::create_dir_all(&sessions).unwrap();
  let parent = sessions.join("p.jsonl");
  write_session(&parent, "p", 1);
  let child = dir.join("c.jsonl");
  write_session(&child, "c", 2);
  let ledger = RlmSpawnLedger::new(&dir, &sessions, |_| {});
  ledger
    .append_spawn(&RlmSpawnInput {
      child_id: "sub-7".into(),
      parent: parent.to_string_lossy().into(),
      child: child.to_string_lossy().into(),
      depth: 1,
      name: "worker".into(),
    })
    .unwrap();
  let mut walked = walk_passive_rlm_children(
    &ledger,
    &[RosterWalkRoot {
      session_file: parent.clone(),
      active_session_id: Some("act-9".into()),
    }],
  )
  .unwrap();
  assert_eq!(walked.len(), 1);
  let row = passive_child_summary(&walked[0]);
  assert_eq!(row["runtimeKind"], "subagent");
  assert_eq!(row["rlmChildId"], "sub-7");
  assert_eq!(row["rlmParentNodeId"], "sub-7");
  assert_eq!(
    row["parentSessionPath"].as_str(),
    Some(parent.canonicalize().unwrap().to_string_lossy().as_ref())
  );
  assert_eq!(row["parentActiveSessionId"], "act-9");
  assert_eq!(row["lifecycle"], "live");
  assert_eq!(row["activity"], "idle");
  assert_eq!(row["messageCount"], 2);
  let info = passive_child_info(walked.remove(0));
  assert_eq!(info.rlm_depth, 1);
  assert!(info.parent_session_path.is_some());
}
