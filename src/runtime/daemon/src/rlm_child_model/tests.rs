use super::*;
use crate::model_allowlist::DaemonAllowlist;
use serde_json::json;

/// A models.json custom provider, like the eukhe-core registry tests.
fn write_catalog(dir: &Path) {
  std::fs::create_dir_all(dir).unwrap();
  std::fs::write(
            dir.join("models.json"),
            json!({
                "providers": {
                    "test-provider": {
                        "baseUrl": "http://localhost:9",
                        "apiKey": "test-key",
                        "api": "openai-completions",
                        "models": [
                            { "id": "glm-5.3", "name": "GLM 5.3", "contextWindow": 1000, "maxTokens": 100 },
                            { "id": "glm-5.3-turbo", "name": "GLM Turbo", "contextWindow": 1000, "maxTokens": 100 }
                        ]
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
}

#[test]
fn resolves_parent_exact_and_short_form_references() {
  let dir = tempfile::TempDir::new().unwrap();
  write_catalog(dir.path());
  // No reference inherits the parent model.
  let resolved = resolve_child_model(
    dir.path(),
    None,
    Some("test-provider/glm-5.3"),
    "subagent",
    &DaemonAllowlist::Unrestricted,
  )
  .unwrap();
  assert_eq!(resolved, "test-provider/glm-5.3");
  // Parent equality short-circuits even a catalog refresh miss.
  let resolved = resolve_child_model(
    dir.path(),
    Some("Test-Provider/GLM-5.3"),
    Some("test-provider/glm-5.3"),
    "subagent",
    &DaemonAllowlist::Unrestricted,
  )
  .unwrap();
  assert_eq!(resolved, "test-provider/glm-5.3");
  // Exact catalog selector.
  let resolved = resolve_child_model(
    dir.path(),
    Some("test-provider/glm-5.3-turbo"),
    Some("test-provider/glm-5.3"),
    "subagent",
    &DaemonAllowlist::Unrestricted,
  )
  .unwrap();
  assert_eq!(resolved, "test-provider/glm-5.3-turbo");
  // Unique short form.
  let resolved = resolve_child_model(
    dir.path(),
    Some("glm-5.3-turbo"),
    Some("test-provider/glm-5.3"),
    "subagent",
    &DaemonAllowlist::Unrestricted,
  )
  .unwrap();
  assert_eq!(resolved, "test-provider/glm-5.3-turbo");
  // No reference and no parent model: the report of it.
  let error = resolve_child_model(
    dir.path(),
    None,
    None,
    "subagent",
    &DaemonAllowlist::Unrestricted,
  )
  .unwrap_err();
  assert_eq!(error.to_string(), NO_CHILD_MODEL);
}

#[test]
fn the_allowlist_refuses_resolved_models_loudly() {
  let dir = tempfile::TempDir::new().unwrap();
  write_catalog(dir.path());
  let allow =
    crate::model_allowlist::DaemonAllowlist::Allowed(vec!["local-inference/*".to_string()]);
  // An explicit reference that resolves but sits outside the
  // allowlist fails with the typed refusal, never a fallback.
  let error = resolve_child_model(
    dir.path(),
    Some("test-provider/glm-5.3"),
    None,
    "subagent",
    &allow,
  )
  .unwrap_err();
  let refusal = error
    .downcast_ref::<eukhe_core::providers::models::ModelAllowlistRefusal>()
    .expect("typed refusal");
  assert_eq!(refusal.selector, "test-provider/glm-5.3");
  assert!(
    error
      .to_string()
      .contains("blocked by the daemon model allowlist"),
    "{error}"
  );
  // An inherited parent model outside the allowlist refuses too:
  // inheritance is a resolution, not an exemption.
  let error = resolve_child_model(
    dir.path(),
    None,
    Some("test-provider/glm-5.3"),
    "subagent",
    &allow,
  )
  .unwrap_err();
  assert!(
    error
      .downcast_ref::<eukhe_core::providers::models::ModelAllowlistRefusal>()
      .is_some(),
    "{error}"
  );
  // A reference matching the allowlist passes the gate.
  let resolved = resolve_child_model(
    dir.path(),
    Some("test-provider/glm-5.3"),
    None,
    "subagent",
    &crate::model_allowlist::DaemonAllowlist::Allowed(vec!["test-provider/*".to_string()]),
  )
  .unwrap();
  assert_eq!(resolved, "test-provider/glm-5.3");
  // No allowlist configured keeps the TS behavior.
  let resolved = resolve_child_model(
    dir.path(),
    Some("test-provider/glm-5.3"),
    None,
    "subagent",
    &DaemonAllowlist::Unrestricted,
  )
  .unwrap();
  assert_eq!(resolved, "test-provider/glm-5.3");
}

#[test]
fn unmatched_references_carry_the_ts_error_with_close_matches() {
  let dir = tempfile::TempDir::new().unwrap();
  write_catalog(dir.path());
  let error = resolve_child_model(
    dir.path(),
    Some("test-provi"),
    Some("test-provider/glm-5.3"),
    "subagent",
    &DaemonAllowlist::Unrestricted,
  )
  .unwrap_err();
  let message = error.to_string();
  assert!(
            message.starts_with(
                "Requested subagent model \"test-provi\" is unavailable, unauthenticated, or expired; selectors use the form \"provider/model-id\""
            ),
            "{message}"
        );
  // Close matches list full selectors, nearest first.
  assert!(
    message.contains("close matches: \"test-provider/glm-5.3\""),
    "{message}"
  );
  // A reference matching nothing at all omits the close-match list.
  let error = resolve_child_model(
    dir.path(),
    Some("zzz"),
    Some("test-provider/glm-5.3"),
    "subagent",
    &DaemonAllowlist::Unrestricted,
  )
  .unwrap_err();
  assert!(!error.to_string().contains("close matches:"), "{error}");
}

/// Regression: `subagentDefaultModel` was never read. A spawn without
/// `model` now runs on the configured default, an explicit reference
/// still wins, and main's worker keeps inheriting the parent.
#[test]
fn a_spawn_without_a_model_uses_the_subagent_default_setting() {
  let dir = tempfile::TempDir::new().unwrap();
  write_catalog(dir.path());
  let cwd = dir.path().join("project");
  std::fs::create_dir_all(&cwd).unwrap();
  let resolve = |reference: Option<&str>, unpinned: UnpinnedChildModel| {
    resolve_child_model_from_settings(
      &cwd,
      dir.path(),
      reference,
      Some("test-provider/glm-5.3"),
      "subagent",
      unpinned,
    )
    .unwrap()
  };
  // Unset: the parent's model, exactly as before.
  assert_eq!(
    resolve(None, UnpinnedChildModel::SubagentDefault),
    "test-provider/glm-5.3"
  );
  std::fs::write(
    dir.path().join("settings.json"),
    json!({ "subagentDefaultModel": "glm-5.3-turbo" }).to_string(),
  )
  .unwrap();
  let resolved = [
    resolve(None, UnpinnedChildModel::SubagentDefault),
    resolve(
      Some("test-provider/glm-5.3"),
      UnpinnedChildModel::SubagentDefault,
    ),
    resolve(None, UnpinnedChildModel::Parent),
  ];
  assert_eq!(
    resolved,
    [
      "test-provider/glm-5.3-turbo".to_string(),
      "test-provider/glm-5.3".to_string(),
      "test-provider/glm-5.3".to_string(),
    ]
  );
}

/// A child with no reference and no parent model runs on the first
/// configured model whose provider has credentials; with none, the
/// spawn ends with the report of it.
#[test]
fn a_spawn_with_no_model_anywhere_takes_the_first_configured_model() {
  let dir = tempfile::TempDir::new().unwrap();
  write_catalog(dir.path());
  let cwd = dir.path().join("project");
  std::fs::create_dir_all(&cwd).unwrap();
  let resolve = || {
    resolve_child_model_from_settings(
      &cwd,
      dir.path(),
      None,
      None,
      "subagent",
      UnpinnedChildModel::Parent,
    )
    .map_err(|error| error.to_string())
  };
  let unset = resolve();
  std::fs::write(
    dir.path().join("settings.json"),
    json!({
        "enabledModels": ["absent/model", "test-provider/glm-5.3-turbo"],
        "defaultProvider": "test-provider",
        "defaultModel": "glm-5.3",
    })
    .to_string(),
  )
  .unwrap();
  assert_eq!(
    [unset, resolve()],
    [
      Err(NO_CHILD_MODEL.to_owned()),
      Ok("test-provider/glm-5.3-turbo".to_owned())
    ]
  );
}

#[test]
fn thinking_support_follows_the_resolved_model() {
  let dir = tempfile::TempDir::new().unwrap();
  write_catalog(dir.path());
  // The custom catalog model is non-reasoning: only "off" is supported.
  assert_thinking_supported(dir.path(), Some("off"), "test-provider/glm-5.3").unwrap();
  let error =
    assert_thinking_supported(dir.path(), Some("high"), "test-provider/glm-5.3").unwrap_err();
  assert_eq!(
            error.to_string(),
            "Requested thinking level \"high\" is not supported by model \"test-provider/glm-5.3\"; supported levels: off"
        );
  // A model outside the catalog (scripted verification models) passes.
  assert_thinking_supported(dir.path(), Some("high"), "scripted/faux-1").unwrap();
}

#[test]
fn roster_text_is_collapsed_and_capped() {
  let preview = compact_rlm_text("  a\nshort   answer ");
  assert_eq!(preview, "a short answer");
  let long_answer = "x".repeat(ANSWER_PREVIEW_MAX_CHARS + 50);
  let preview = compact_rlm_text(&long_answer);
  assert_eq!(preview.chars().count(), ANSWER_PREVIEW_MAX_CHARS);
  assert!(preview.ends_with("..."));
}
