use super::*;

fn entry(id: &str, kind: RefinementKind, scope: HarnessScope, content: &str) -> HarnessEntry {
  HarnessEntry {
    id: id.to_string(),
    kind,
    title: format!("Entry {id}"),
    content: content.to_string(),
    path: format!("/h/{id}"),
    scope: Some(scope),
    reference: serde_json::Map::default(),
    arguments: serde_json::Map::default(),
    metadata: serde_json::Map::default(),
    source: "test".to_string(),
    created_at: "2024-01-01T00:00:00.000Z".to_string(),
    updated_at: "2024-01-01T00:00:00.000Z".to_string(),
    version: 1,
  }
}

#[test]
fn factory_opt_in_reads_leniently_and_fails_closed() {
  let tmp = tempfile::tempdir().unwrap();
  // No settings file: the opt-in default is disabled.
  assert!(!factory_enabled(tmp.path()));
  // The enabled shape the settings surface writes.
  std::fs::write(
    tmp.path().join(FACTORY_SETTINGS_FILE_NAME),
    r#"{"factory": {"enabled": true}, "compaction": {"enabled": true}}"#,
  )
  .unwrap();
  assert!(factory_enabled(tmp.path()));
  // An explicit false stays disabled.
  std::fs::write(
    tmp.path().join(FACTORY_SETTINGS_FILE_NAME),
    r#"{"factory": {"enabled": false}}"#,
  )
  .unwrap();
  assert!(!factory_enabled(tmp.path()));
  // A wrong-typed value reads as unset, which means disabled.
  std::fs::write(
    tmp.path().join(FACTORY_SETTINGS_FILE_NAME),
    r#"{"factory": {"enabled": "yes"}, "factory.enabled": true}"#,
  )
  .unwrap();
  assert!(!factory_enabled(tmp.path()));
  // A missing key is unset.
  std::fs::write(
    tmp.path().join(FACTORY_SETTINGS_FILE_NAME),
    r#"{"compaction": {}}"#,
  )
  .unwrap();
  assert!(!factory_enabled(tmp.path()));
  // A corrupt document reads as the disabled default, never a crash.
  std::fs::write(tmp.path().join(FACTORY_SETTINGS_FILE_NAME), "{ not json").unwrap();
  assert!(!factory_enabled(tmp.path()));
  // The refusal is the one exact message, byte-identical to the
  // kernel-side FACTORY_DISABLED_MESSAGE (rlm/factory.py).
  assert_eq!(
    FACTORY_DISABLED_MESSAGE,
    "the factory is disabled; run /factory on to enable it"
  );
}

#[test]
fn state_round_trips_and_degrades_gracefully() {
  let tmp = tempfile::tempdir().unwrap();
  let dir = get_global_harness_state_dir(tmp.path());
  // Missing dir loads empty.
  let state = load_harness_state(&dir, HarnessScope::Global);
  assert_eq!(state.refinements.len(), 0);
  // Save + reload preserves entries.
  let mut state = empty_harness_state();
  state
    .entries
    .get_mut(&RefinementKind::Memory)
    .unwrap()
    .insert(
      "m1".to_string(),
      entry("m1", RefinementKind::Memory, HarnessScope::Global, "a fact"),
    );
  save_harness_state(&dir, &state).unwrap();
  let loaded = load_harness_state(&dir, HarnessScope::Global);
  assert_eq!(
    loaded.entries[&RefinementKind::Memory]["m1"].content,
    "a fact"
  );
  // Corrupt content degrades to empty instead of panicking.
  std::fs::write(get_harness_state_path(&dir), "not json").unwrap();
  assert!(
    load_harness_state(&dir, HarnessScope::Global).entries[&RefinementKind::Memory].is_empty()
  );
}

/// Per-call-site served-path oracle: the harness save takes exactly one
/// fsync branch (the refined harness is not regenerable), landing
/// exactly `to_string_pretty(state) + "\n"` bytes.
#[test]
fn harness_save_takes_exactly_one_fsync() {
  let tmp = tempfile::tempdir().unwrap();
  let dir = get_global_harness_state_dir(tmp.path());
  let mut state = empty_harness_state();
  state
    .entries
    .get_mut(&RefinementKind::Memory)
    .unwrap()
    .insert(
      "m1".to_string(),
      entry("m1", RefinementKind::Memory, HarnessScope::Global, "a fact"),
    );
  let expected = format!("{}\n", serde_json::to_string_pretty(&state).unwrap());
  let before = crate::resources::settings::storage::opt_in_fsync_calls();
  let written = save_harness_state(&dir, &state).unwrap();
  assert_eq!(
    crate::resources::settings::storage::opt_in_fsync_calls(),
    before + 1,
    "the harness save must flush the temp file before the rename"
  );
  assert_eq!(written, get_harness_state_path(&dir));
  assert_eq!(
    std::fs::read_to_string(get_harness_state_path(&dir)).unwrap(),
    expected
  );
}

#[test]
fn concurrent_update_harness_state_writes_all_land() {
  let tmp = tempfile::tempdir().unwrap();
  let dir = get_global_harness_state_dir(tmp.path());
  std::thread::scope(|scope| {
    for worker in 0..8u32 {
      let dir = &dir;
      scope.spawn(move || {
        for i in 0..10u32 {
          let id = format!("m-{worker}-{i}");
          update_harness_state(dir, HarnessScope::Global, |state| {
            let memories = state.entries.get_mut(&RefinementKind::Memory).unwrap();
            memories.insert(
              id.clone(),
              entry(&id, RefinementKind::Memory, HarnessScope::Global, "a fact"),
            );
            memories.len()
          })
          .unwrap();
        }
      });
    }
  });
  let loaded = load_harness_state(&dir, HarnessScope::Global);
  assert_eq!(loaded.entries[&RefinementKind::Memory].len(), 80);
}

#[test]
fn merge_prefixed_local_conflicts() {
  let mut global = empty_harness_state();
  global
    .entries
    .get_mut(&RefinementKind::Memory)
    .unwrap()
    .insert(
      "m1".to_string(),
      entry(
        "m1",
        RefinementKind::Memory,
        HarnessScope::Global,
        "global fact",
      ),
    );
  let mut local = empty_harness_state();
  local
    .entries
    .get_mut(&RefinementKind::Memory)
    .unwrap()
    .insert(
      "m1".to_string(),
      entry(
        "m1",
        RefinementKind::Memory,
        HarnessScope::Local,
        "local fact",
      ),
    );
  local
    .entries
    .get_mut(&RefinementKind::Memory)
    .unwrap()
    .insert(
      "m2".to_string(),
      entry(
        "m2",
        RefinementKind::Memory,
        HarnessScope::Local,
        "local only",
      ),
    );
  let merged = merge_harness_states(&global, Some(&local));
  let memories = &merged.entries[&RefinementKind::Memory];
  assert_eq!(memories.len(), 3);
  assert_eq!(memories["m1"].scope, Some(HarnessScope::Global));
  assert_eq!(memories["local:m1"].scope, Some(HarnessScope::Local));
  assert_eq!(memories["m2"].content, "local only");
}

#[test]
fn history_append_load_merge() {
  let tmp = tempfile::tempdir().unwrap();
  let dir = get_global_harness_state_dir(tmp.path());
  let result = RefinementResult {
    id: "r1".to_string(),
    summary: "add a memory".to_string(),
    rationale: "reused twice".to_string(),
    expected_outcome: "faster routing".to_string(),
    applied_edits: vec![],
    harness_state_path: get_harness_state_path(&dir).display().to_string(),
    rollback_of: None,
    scope: None,
  };
  append_global_refinement(&dir, &result).unwrap();
  let loaded = load_global_refinement_history(&dir);
  assert_eq!(loaded.len(), 1);
  assert_eq!(loaded[0].scope, Some(HarnessScope::Global));
  // Session history wins on id conflicts.
  let mut session_result = result;
  session_result.summary = "session version".to_string();
  let merged = merge_refinement_history(&loaded, &[session_result]);
  assert_eq!(merged.len(), 1);
  assert_eq!(merged[0].summary, "session version");
  assert_eq!(merged[0].scope, Some(HarnessScope::Global));
}

#[test]
fn notice_body_digest_notation() {
  let result = RefinementResult {
    id: "r1".to_string(),
    summary: "created a memory about the flaky test".to_string(),
    rationale: String::new(),
    expected_outcome: String::new(),
    applied_edits: vec![AppliedRefinementEdit {
      action: RefinementAction::Create,
      kind: RefinementKind::Memory,
      id: "m1".to_string(),
      before: None,
      after: Some(entry(
        "m1",
        RefinementKind::Memory,
        HarnessScope::Global,
        "dup tests are flaky",
      )),
      applied: true,
      error: None,
      reason: None,
      title: None,
      content: None,
      path: None,
      reference: None,
      arguments: None,
      metadata: None,
    }],
    harness_state_path: String::new(),
    rollback_of: None,
    scope: None,
  };
  let body = format_refinement_notice_body(&result);
  assert!(body.starts_with("created a memory about the flaky test"));
  assert!(body.contains("- create memory [global:m1] Entry m1: dup tests are flaky"));
  // Scope inference from edits.
  assert_eq!(
    infer_refinement_result_scope(&result),
    Some(HarnessScope::Global)
  );
}
