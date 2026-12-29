use super::*;

/// One durable descriptor from a JSON literal (the same fields the
/// supervisor persists at launch).
fn descriptor(runtime_metadata: Option<Value>) -> DaemonWorkerDescriptor {
  let mut create_command = json!({
      "sessionPath": "/tmp/child.jsonl",
      "noSession": false,
      "cwd": "/work",
  });
  if let Some(metadata) = runtime_metadata {
    create_command["runtimeMetadata"] = metadata;
  }
  serde_json::from_value(json!({
      "version": 2,
      "workerId": "w-child",
      "pid": 42,
      "socketPath": "/tmp/w.sock",
      "recoveryJournalPath": "/tmp/w.recovery.jsonl",
      "supervisorSocketPath": "/tmp/s.sock",
      "authenticationToken": "token",
      "rootActiveSessionId": "child-root",
      "createdAt": "t",
      "updatedAt": "t",
      "lifecycle": "starting",
      "consecutiveFailures": 0,
      "createCommand": create_command,
  }))
  .expect("descriptor json")
}

#[test]
fn a_subagent_names_its_parent_by_active_session_id() {
  let metadata = json!({
      "kind": "subagent",
      "rlmChildId": "sub-1",
      "parentActiveSessionId": "parent-root",
      "rlmDepth": 1,
  });
  let child = descriptor(Some(metadata));
  assert!(child_names_parent(&child, "parent-root"));
  assert!(!child_names_parent(&child, "another-root"));
}

#[test]
fn a_top_level_session_never_matches_a_parent() {
  // No runtime metadata: a plain top-level session create.
  assert!(!child_names_parent(&descriptor(None), "parent-root"));
  // Runtime metadata without a parent link never matches either.
  let root = descriptor(Some(json!({ "kind": "root" })));
  assert!(!child_names_parent(&root, "parent-root"));
}

#[test]
fn a_failed_stop_keeps_the_child_open_for_retry() {
  assert_eq!(
    close_outcome_after_stop(&Ok(StopOutcome::Settled)),
    ChildClose::Closed
  );
  assert_eq!(
    close_outcome_after_stop(&Err(anyhow::anyhow!("tombstone write failed"))),
    ChildClose::Open
  );
}
