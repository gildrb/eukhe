use super::*;

fn write_settings(dir: &Path, value: &str) {
  std::fs::create_dir_all(dir).unwrap();
  std::fs::write(dir.join("settings.json"), value).unwrap();
}

#[test]
fn load_reads_the_global_scope_only() {
  let dir = tempfile::tempdir().expect("tempdir");
  let agent_dir = dir.path().join("agent");
  // No settings: unrestricted.
  assert!(matches!(
    load(dir.path(), &agent_dir),
    DaemonAllowlist::Unrestricted
  ));
  // The global scope carries the allowlist.
  write_settings(&agent_dir, r#"{"allowedModels": ["local-inference/*"]}"#);
  assert_eq!(
    load(dir.path(), &agent_dir),
    DaemonAllowlist::Allowed(vec!["local-inference/*".to_string()])
  );
  // A project scope cannot weaken the global pin: the project dir is
  // the temp dir itself.
  write_settings(&dir.path().join(".eukhe"), r#"{"allowedModels": []}"#);
  assert_eq!(
    load(dir.path(), &agent_dir),
    DaemonAllowlist::Allowed(vec!["local-inference/*".to_string()])
  );
}

#[test]
fn load_trims_and_drops_empty_lists() {
  let dir = tempfile::tempdir().expect("tempdir");
  let agent_dir = dir.path().join("agent");
  write_settings(
    &agent_dir,
    r#"{"allowedModels": ["  local-inference/internal/*  ", ""]}"#,
  );
  assert_eq!(
    load(dir.path(), &agent_dir),
    DaemonAllowlist::Allowed(vec!["local-inference/internal/*".to_string()])
  );
  // A list that trims to empty behaves as unset.
  write_settings(&agent_dir, r#"{"allowedModels": [" ", ""]}"#);
  assert!(matches!(
    load(dir.path(), &agent_dir),
    DaemonAllowlist::Unrestricted
  ));
}

#[test]
fn assert_allowed_passes_without_an_allowlist_and_types_the_refusal() {
  // No allowlist: everything passes (TS parity).
  assert_allowed(&DaemonAllowlist::Unrestricted, "anything/model").unwrap();
  // Allowed by the allowlist.
  let allow = DaemonAllowlist::Allowed(vec!["local-inference/*".to_string()]);
  assert_allowed(&allow, "local-inference/internal/glm-5.3-fast").unwrap();
  // Refused: the typed error downcasts for callers.
  let error = assert_allowed(&allow, "zai/glm-5.3").expect_err("refused");
  let refusal = error
    .downcast_ref::<ModelAllowlistRefusal>()
    .expect("typed refusal");
  assert_eq!(refusal.selector, "zai/glm-5.3");
}

/// A settings document that cannot be loaded fails CLOSED: the
/// configured policy is unknown, so the gate refuses every resolution
/// with a loud error instead of bypassing the allowlist.
#[test]
fn an_unreadable_settings_document_fails_closed() {
  let dir = tempfile::tempdir().expect("tempdir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).unwrap();
  std::fs::write(agent_dir.join("settings.json"), "{ not json").unwrap();
  let state = load(dir.path(), &agent_dir);
  assert!(matches!(state, DaemonAllowlist::Unreadable(_)));
  // The gate refuses a would-be-allowed model while unreadable...
  let error = assert_allowed(&state, "local-inference/mock-1").expect_err("fail closed");
  let message = error.to_string();
  assert!(message.contains("could not be read"), "{message}");
  assert!(message.contains("fails closed"), "{message}");
  assert!(
    error.downcast_ref::<ModelAllowlistRefusal>().is_none(),
    "fail-closed is not a pattern refusal"
  );
  // ...and passes nothing as Unrestricted when the document is gone.
  std::fs::remove_file(agent_dir.join("settings.json")).unwrap();
  let state = load(dir.path(), &agent_dir);
  assert!(matches!(state, DaemonAllowlist::Unrestricted));
}

/// A PRESENT-but-malformed `allowedModels` (a wrong-typed known field,
/// which the lenient settings load drops to unset) fails closed instead
/// of silently unrestricted; an explicit `null` stays unset (TS parity).
#[test]
fn a_malformed_allowed_models_value_fails_closed() {
  let dir = tempfile::tempdir().expect("tempdir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).unwrap();
  std::fs::write(
    agent_dir.join("settings.json"),
    r#"{"allowedModels": "local-inference/*"}"#,
  )
  .unwrap();
  assert!(matches!(
    load(dir.path(), &agent_dir),
    DaemonAllowlist::Unreadable(_)
  ));
  std::fs::write(
    agent_dir.join("settings.json"),
    r#"{"allowedModels": ["local-inference/*", 42]}"#,
  )
  .unwrap();
  assert!(matches!(
    load(dir.path(), &agent_dir),
    DaemonAllowlist::Unreadable(_)
  ));
  // Explicit null behaves as unset, and a valid empty list stays
  // unrestricted (the documented trim rule).
  std::fs::write(
    agent_dir.join("settings.json"),
    r#"{"allowedModels": null}"#,
  )
  .unwrap();
  assert!(matches!(
    load(dir.path(), &agent_dir),
    DaemonAllowlist::Unrestricted
  ));
  std::fs::write(agent_dir.join("settings.json"), r#"{"allowedModels": []}"#).unwrap();
  assert!(matches!(
    load(dir.path(), &agent_dir),
    DaemonAllowlist::Unrestricted
  ));
}

/// A syntactically valid NON-OBJECT global document (`[]`, `"bad"`)
/// is a corrupted settings document, not an absent key: the guard
/// fails closed (a shapeless document must never read as an
/// unrestricted policy).
#[test]
fn a_non_object_global_document_fails_closed() {
  let dir = tempfile::tempdir().expect("tempdir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).unwrap();
  for corrupted in ["[]", r#""bad""#, "42"] {
    std::fs::write(agent_dir.join("settings.json"), corrupted).unwrap();
    let state = load(dir.path(), &agent_dir);
    assert!(
      matches!(state, DaemonAllowlist::Unreadable(_)),
      "{corrupted} must fail closed, got {state:?}"
    );
    // The gate refuses every resolution while the document is
    // shapeless — never the typed pattern refusal.
    let error = assert_allowed(&state, "local-inference/mock-1").expect_err("closed");
    assert!(
      error.downcast_ref::<ModelAllowlistRefusal>().is_none(),
      "fail-closed is not a pattern refusal"
    );
  }
}
