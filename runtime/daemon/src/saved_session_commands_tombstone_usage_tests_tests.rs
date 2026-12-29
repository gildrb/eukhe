use super::*;
use crate::session_store::SessionFile;
use serde_json::json;

/// TS `tombstoneSavedSessionDelete`: the two phases in one call. The
/// real delete handler keeps the phases SPLIT (the capture must ride
/// the file being alive and the tombstone waits for the removal to
/// succeed); only the tests use the combined shape.
fn tombstone_saved_session_delete(
  agent_dir: &Path,
  sessions_dir: &Path,
  session_path: &str,
  known_runtime_kind: Option<&str>,
) -> usize {
  let capture = capture_saved_session_delete(session_path, known_runtime_kind);
  tombstone_saved_session_delete_captured(agent_dir, sessions_dir, &capture)
}

fn write_child_with_usage(dir: &Path) -> PathBuf {
  let mut session = SessionFile::create("/work", None, 0);
  let path = dir.join(format!("{}.jsonl", session.session_id()));
  session.set_path(path.clone());
  session.append_message(&json!({"role": "user", "content": "hi", "timestamp": 1u64}));
  session.rewrite().unwrap();
  let usage_row = json!({
      "type": "message", "id": "m1",
      "message": {
          "role": "assistant",
          "usage": {
              "input": 2_000, "output": 200, "cacheRead": 0, "cacheWrite": 0,
              "totalTokens": 2_200,
              "cost": { "input": 0.35, "output": 0.05, "cacheRead": 0.0, "cacheWrite": 0.0, "total": 0.4 }
          }
      }
  });
  {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
      .append(true)
      .open(&path)
      .unwrap();
    writeln!(file, "{usage_row}").unwrap();
  }
  path
}

/// The saved-session delete captures the spend while the file is alive
/// and rides it on the tombstone: the deleted-descendant bucket still
/// bills the parent after the transcript is gone (the Rust-side
/// instance of TS #2506's Macroscope race - a tombstone whose usage
/// read lands after the trash finds nothing).
#[test]
fn saved_session_delete_captures_usage_before_the_unlink() {
  let root = tempfile::tempdir().unwrap();
  let agent_dir = root.path().join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).unwrap();
  let parent = sessions_dir.join("p.jsonl");
  let child = write_child_with_usage(&sessions_dir);
  std::fs::write(&parent, "{}").unwrap();
  let ledger = crate::rlm_ledger::RlmSpawnLedger::new(&agent_dir, &sessions_dir, |_| {});
  ledger
    .append_spawn(&crate::rlm_ledger::RlmSpawnInput {
      child_id: "sub-1".to_string(),
      parent: parent.to_string_lossy().to_string(),
      child: child.to_string_lossy().to_string(),
      depth: 1,
      name: "lane".to_string(),
    })
    .unwrap();
  // The delete (a known subagent): the tombstone captures pre-unlink.
  let captured = tombstone_saved_session_delete(
    &agent_dir,
    &sessions_dir,
    &child.to_string_lossy(),
    Some("subagent"),
  );
  assert_eq!(captured, 1, "the one edge received the snapshot");
  let edges = ledger.edges(true).unwrap();
  assert_eq!(edges.len(), 1);
  let snapshot = edges[0]
    .deleted_usage
    .clone()
    .expect("the snapshot rides the tombstone");
  assert!((snapshot.cost - 0.4).abs() < 1e-9);
  // The file goes (the trash/unlink below the tombstone): the bucket
  // survives the removal - the snapshot is the source, not the file.
  std::fs::remove_file(&child).unwrap();
  let bucket = ledger.deleted_descendant_usage_by_parent().unwrap();
  let parent_key = crate::lease::canonical_session_path(&parent)
    .to_string_lossy()
    .to_string();
  assert!(
    (bucket[&parent_key].cost - 0.4).abs() < 1e-9,
    "the spend survives the transcript's removal"
  );
}

/// A positively top-level session never tombstones (no capture, no
/// bucket): the delete is a plain file removal.
#[test]
fn top_level_deletes_never_capture() {
  let root = tempfile::tempdir().unwrap();
  let agent_dir = root.path().join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).unwrap();
  let top = write_child_with_usage(&sessions_dir);
  let captured = tombstone_saved_session_delete(
    &agent_dir,
    &sessions_dir,
    &top.to_string_lossy(),
    Some("top-level"),
  );
  assert_eq!(captured, 0, "nothing tombstoned, nothing captured");
  let ledger = crate::rlm_ledger::RlmSpawnLedger::new(&agent_dir, &sessions_dir, |_| {});
  assert!(
    ledger.edges(true).unwrap().is_empty(),
    "no edges, no tombstone"
  );
}

/// A final-component symlink delete keys the edge at its TARGET while
/// the link exists; the post-unlink phase 2 must reuse that key (the
/// link is gone, so re-canonicalizing the caller's path answers the
/// fallback form and would miss the edge entirely).
#[test]
fn symlink_delete_tombstones_the_edge_keyed_at_the_target() {
  let root = tempfile::tempdir().unwrap();
  let agent_dir = root.path().join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).unwrap();
  let (parent, child) = {
    let parent = sessions_dir.join("p.jsonl");
    let child = write_child_with_usage(&sessions_dir);
    std::fs::write(&parent, "{}").unwrap();
    (parent, child)
  };
  let ledger = crate::rlm_ledger::RlmSpawnLedger::new(&agent_dir, &sessions_dir, |_| {});
  ledger
    .append_spawn(&crate::rlm_ledger::RlmSpawnInput {
      child_id: "sub-9".into(),
      parent: parent.to_string_lossy().into(),
      child: child.to_string_lossy().into(),
      depth: 1,
      name: "w".into(),
    })
    .unwrap();
  let link = sessions_dir.join("link-to-child.jsonl");
  std::os::unix::fs::symlink(&child, &link).unwrap();
  let capture = capture_saved_session_delete(&link.to_string_lossy(), Some("subagent"));
  std::fs::remove_file(&link).unwrap();
  let captured = tombstone_saved_session_delete_captured(&agent_dir, &sessions_dir, &capture);
  assert_eq!(
    captured, 1,
    "the pre-unlink key finds the edge the symlink pointed at"
  );
  let edges = ledger.edges(true).unwrap();
  assert_eq!(edges.len(), 1);
  assert_eq!(
    edges[0].deleted,
    Some(crate::rlm_ledger::RlmLedgerDeleteReason::User),
    "the edge is tombstoned, not left live"
  );
  assert!(
    edges[0].deleted_usage.is_some(),
    "the captured usage rode the tombstone"
  );
}

/// A non-regular session path (a FIFO) is never a session: the
/// capture reads nothing there - the blocking open would hang a
/// FIFO's read forever - and the tombstone still lands bare.
#[test]
fn a_non_regular_session_path_captures_nothing() {
  // The short tempfile dir name keeps the socket path below the
  // 108-byte SUN_LEN even under a long TMPDIR.
  let root = tempfile::tempdir().unwrap();
  let agent_dir = root.path().join("agent");
  let sessions_dir = agent_dir.join("sessions");
  std::fs::create_dir_all(&sessions_dir).unwrap();
  let parent = sessions_dir.join("p.jsonl");
  std::fs::write(&parent, "{}").unwrap();
  let fifo = sessions_dir.join("fifo.jsonl");
  std::os::unix::net::UnixListener::bind(&fifo).unwrap();
  let ledger = crate::rlm_ledger::RlmSpawnLedger::new(&agent_dir, &sessions_dir, |_| {});
  ledger
    .append_spawn(&crate::rlm_ledger::RlmSpawnInput {
      child_id: "sub-9".into(),
      parent: parent.to_string_lossy().into(),
      child: fifo.to_string_lossy().into(),
      depth: 1,
      name: "w".into(),
    })
    .unwrap();
  let capture = capture_saved_session_delete(&fifo.to_string_lossy(), None);
  match &capture {
    SavedDeleteCapture::Child {
      usage,
      canonical_path,
    } => {
      assert!(
        usage.is_none(),
        "a non-regular path captures no usage (no blocking read)"
      );
      // The key is the canonical path (macOS's temp dir sits
      // behind the /var -> /private/var symlink).
      assert_eq!(
        canonical_path,
        &fifo.canonicalize().unwrap().to_string_lossy()
      );
    }
    SavedDeleteCapture::TopLevel => {
      panic!("an unreadable non-regular path is never positively top-level")
    }
  }
  let captured = tombstone_saved_session_delete_captured(&agent_dir, &sessions_dir, &capture);
  assert_eq!(captured, 0, "no usage snapshot to carry");
  let edges = ledger.edges(true).unwrap();
  assert_eq!(
    edges[0].deleted,
    Some(crate::rlm_ledger::RlmLedgerDeleteReason::User),
    "the tombstone still lands bare"
  );
}
