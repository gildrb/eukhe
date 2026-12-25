use super::*;

#[test]
fn record_indexes_by_active_id_and_file() {
  let table = SessionBindingTable::new();
  assert!(table
    .record("worker-1", Some("sess-uuid"), Some("/tmp/sess.jsonl"))
    .is_none());
  let binding = table.binding_for("worker-1").expect("binding");
  assert_eq!(binding.active_session_id, "worker-1");
  assert_eq!(binding.session_id.as_deref(), Some("sess-uuid"));
  assert_eq!(binding.session_file.as_deref(), Some("/tmp/sess.jsonl"));
}

#[test]
fn supersede_repoints_the_old_id_at_the_new_binding() {
  let table = SessionBindingTable::new();
  table.record("worker-1", Some("sess-uuid"), Some("/tmp/sess.jsonl"));
  let superseded = table
    .record("worker-2", Some("sess-uuid"), Some("/tmp/sess.jsonl"))
    .expect("supersede reported");
  assert_eq!(superseded.0, vec!["worker-1".to_string()]);
  // The pair carries the NEW binding - what the supersede event
  // advertises as the rebind target.
  assert_eq!(superseded.1.active_session_id, "worker-2");
  // The old id addresses the session's CURRENT binding.
  let through_old = table.binding_for("worker-1").expect("old id still bound");
  assert_eq!(through_old.active_session_id, "worker-2");
  assert_eq!(through_old.session_file.as_deref(), Some("/tmp/sess.jsonl"));
  // The new id works directly.
  assert_eq!(
    table
      .binding_for("worker-2")
      .expect("new id")
      .active_session_id,
    "worker-2"
  );
}

#[test]
fn a_second_supersede_repoints_every_older_id() {
  let table = SessionBindingTable::new();
  table.record("worker-1", Some("sess-uuid"), Some("/tmp/sess.jsonl"));
  table.record("worker-2", Some("sess-uuid"), Some("/tmp/sess.jsonl"));
  let superseded = table
    .record("worker-3", Some("sess-uuid"), Some("/tmp/sess.jsonl"))
    .expect("supersede reported");
  // BOTH older ids are reported (sorted) - each gets its own
  // supersede event - and both converge on the current binding.
  assert_eq!(
    superseded.0,
    vec!["worker-1".to_string(), "worker-2".to_string()]
  );
  assert_eq!(
    table
      .binding_for("worker-1")
      .expect("oldest id")
      .active_session_id,
    "worker-3"
  );
  assert_eq!(
    table
      .binding_for("worker-2")
      .expect("middle id")
      .active_session_id,
    "worker-3"
  );
}

#[test]
fn rebinding_the_same_id_is_not_a_supersede() {
  let table = SessionBindingTable::new();
  table.record("worker-1", Some("sess-uuid"), Some("/tmp/sess.jsonl"));
  // A relaunch re-records the same identity: no supersede, no event.
  assert!(table
    .record("worker-1", Some("sess-uuid"), Some("/tmp/sess.jsonl"))
    .is_none());
}

#[test]
fn unknown_and_empty_ids_have_no_binding() {
  let table = SessionBindingTable::new();
  assert!(table.binding_for("never-seen").is_none());
  assert!(table.binding_for("").is_none());
  // Empty ids are never recorded, even with a file.
  assert!(table.record("", None, Some("/tmp/x.jsonl")).is_none());
  assert!(table.binding_for("").is_none());
}

#[test]
fn a_binding_without_a_session_file_never_supersedes() {
  let table = SessionBindingTable::new();
  // A no-session worker (in-memory) has no durable identity to bind
  // and can never serve a rebind: nothing is retained for it.
  assert!(table.record("worker-1", None, None).is_none());
  assert!(table.record("worker-2", None, None).is_none());
  assert!(table.binding_for("worker-1").is_none());
  assert!(table.binding_for("worker-2").is_none());
}

#[test]
fn a_deleted_session_file_forgets_its_ids() {
  let table = SessionBindingTable::new();
  table.record("worker-1", Some("sess-uuid"), Some("/tmp/sess.jsonl"));
  table.record("worker-2", Some("sess-uuid"), Some("/tmp/sess.jsonl"));
  // The file leaves disk (a client delete): no successor worker can
  // ever take it over, so every id addressing it drops with it.
  table.forget_file("/tmp/sess.jsonl");
  assert!(table.binding_for("worker-1").is_none());
  assert!(table.binding_for("worker-2").is_none());
  // A re-record after the prune rebuilds the binding (the delete
  // pruned the old state, not the session's future).
  assert!(table
    .record("worker-3", Some("sess-uuid"), Some("/tmp/sess.jsonl"))
    .is_none());
  assert_eq!(
    table
      .binding_for("worker-3")
      .expect("re-recorded")
      .active_session_id,
    "worker-3"
  );
}

#[test]
fn forgetting_one_file_keeps_other_files_bound() {
  let table = SessionBindingTable::new();
  table.record("worker-1", Some("a"), Some("/tmp/a.jsonl"));
  table.record("worker-2", Some("b"), Some("/tmp/b.jsonl"));
  table.forget_file("/tmp/a.jsonl");
  // The untouched file's ids stay rebindable through their binding.
  assert_eq!(
    table
      .binding_for("worker-2")
      .expect("kept")
      .session_id
      .as_deref(),
    Some("b")
  );
  assert!(table.binding_for("worker-1").is_none());
}

#[test]
fn a_different_session_at_a_reused_file_path_never_supersedes() {
  let table = SessionBindingTable::new();
  table.record("worker-1", Some("sess-a"), Some("/tmp/sess.jsonl"));
  assert!(table
    .record("worker-2", Some("sess-b"), Some("/tmp/sess.jsonl"))
    .is_none());
  assert_eq!(
    table
      .binding_for("worker-1")
      .expect("kept")
      .session_id
      .as_deref(),
    Some("sess-a")
  );
  assert_eq!(
    table
      .binding_for("worker-2")
      .expect("kept")
      .session_id
      .as_deref(),
    Some("sess-b")
  );
}

#[test]
fn an_identity_less_record_never_supersedes() {
  let table = SessionBindingTable::new();
  table.record("worker-1", Some("sess-a"), Some("/tmp/sess.jsonl"));
  assert!(table
    .record("worker-2", None, Some("/tmp/sess.jsonl"))
    .is_none());
  assert_eq!(
    table
      .binding_for("worker-1")
      .expect("kept")
      .session_id
      .as_deref(),
    Some("sess-a")
  );
  let superseded = table
    .record("worker-2", Some("sess-a"), Some("/tmp/sess.jsonl"))
    .expect("supersede at create completion");
  assert_eq!(superseded.0, vec!["worker-1".to_string()]);
}

#[test]
fn two_identity_less_records_never_supersede_each_other() {
  let table = SessionBindingTable::new();
  table.record("worker-1", None, Some("/tmp/sess.jsonl"));
  table.record("worker-2", None, Some("/tmp/sess.jsonl"));
  assert_eq!(
    table
      .binding_for("worker-1")
      .expect("kept")
      .active_session_id,
    "worker-1"
  );
  assert_eq!(
    table
      .binding_for("worker-2")
      .expect("kept")
      .active_session_id,
    "worker-2"
  );
}

#[test]
fn distinct_files_keep_distinct_bindings() {
  let table = SessionBindingTable::new();
  table.record("worker-1", Some("a"), Some("/tmp/a.jsonl"));
  table.record("worker-2", Some("b"), Some("/tmp/b.jsonl"));
  assert_eq!(
    table
      .binding_for("worker-1")
      .expect("a")
      .session_id
      .as_deref(),
    Some("a")
  );
  assert_eq!(
    table
      .binding_for("worker-2")
      .expect("b")
      .session_id
      .as_deref(),
    Some("b")
  );
}
