use std::path::Path;

use anyhow::{anyhow, bail, Result};
use eukhe_ai::models::registry_thinking_levels;
use eukhe_core::durable::fallback;
use eukhe_core::kernel::rlm_runtime::{resolve_rlm_catalog_reference, RlmModelInfo};
use eukhe_core::models::roles::role_model;
use eukhe_types::ai::Model;
use eukhe_types::ai::ModelThinkingLevel;
use eukhe_types::model_roles::ModelRole;

const NO_CHILD_MODEL: &str = "No model for the child: no model was named, the parent has none, and no configured model has a provider with credentials.";
pub const ANSWER_PREVIEW_MAX_CHARS: usize = 160;

#[must_use]
pub fn catalog_models(agent_dir: &Path) -> Vec<RlmModelInfo> {
  let registry = crate::state_getters::worker_model_registry(agent_dir);
  registry
    .get_rlm_searchable_models()
    .into_iter()
    .map(|model| RlmModelInfo {
      provider: model.provider.clone(),
      id: model.id.to_string(),
      name: if model.name.is_empty() {
        model.id.to_string()
      } else {
        model.name.to_string()
      },
    })
    .collect()
}

/// # Errors
pub fn resolve_child_model(
  agent_dir: &Path,
  reference: Option<&str>,
  parent_model: Option<&str>,
  target: &str,
  allowlist: &crate::model_allowlist::DaemonAllowlist,
) -> Result<String> {
  let model = resolve_child_model_unchecked(agent_dir, reference, parent_model, target)?;
  crate::model_allowlist::assert_allowed(allowlist, &model)?;
  Ok(model)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnpinnedChildModel {
  SubagentDefault,
  Parent,
}

/// # Errors
pub fn resolve_child_model_from_settings(
  cwd: &Path,
  agent_dir: &Path,
  reference: Option<&str>,
  parent_model: Option<&str>,
  target: &str,
  unpinned: UnpinnedChildModel,
) -> Result<String> {
  let settings = eukhe_core::settings::SettingsManager::create(cwd, agent_dir);
  let allowlist = crate::model_allowlist::from_settings(&settings);
  let reference = reference
    .map(str::to_string)
    .or_else(|| match unpinned {
      UnpinnedChildModel::SubagentDefault => {
        role_model(settings.cvars(), ModelRole::Subagent).selector
      }
      UnpinnedChildModel::Parent => None,
    })
    .or_else(|| match parent_model {
      Some(_) => None,
      None => first_configured_model(agent_dir, &settings, &allowlist),
    });
  resolve_child_model(
    agent_dir,
    reference.as_deref(),
    parent_model,
    target,
    &allowlist,
  )
}

fn first_configured_model(
  agent_dir: &Path,
  settings: &eukhe_core::settings::SettingsManager,
  allowlist: &crate::model_allowlist::DaemonAllowlist,
) -> Option<String> {
  let registry = crate::state_getters::worker_model_registry(agent_dir);
  let available: Vec<Model> = registry
    .get_rlm_searchable_models()
    .into_iter()
    .cloned()
    .collect();
  fallback::configured_references(settings, &available)
    .into_iter()
    .find(|selector| crate::model_allowlist::assert_allowed(allowlist, selector).is_ok())
}

fn resolve_child_model_unchecked(
  agent_dir: &Path,
  reference: Option<&str>,
  parent_model: Option<&str>,
  target: &str,
) -> Result<String> {
  let Some(reference) = reference else {
    return parent_model
      .map(str::to_string)
      .ok_or_else(|| anyhow!("{NO_CHILD_MODEL}"));
  };
  resolve_rlm_catalog_reference(reference, target, parent_model, || {
    crate::state_getters::worker_model_registry(agent_dir)
  })
}

/// # Errors
pub fn assert_thinking_supported(
  agent_dir: &Path,
  level: Option<&str>,
  selector: &str,
) -> Result<()> {
  let Some(level) = level else {
    return Ok(());
  };
  let Some((provider, id)) = selector.split_once('/') else {
    return Ok(());
  };
  let registry = crate::state_getters::worker_model_registry(agent_dir);
  let Some(model) = registry
    .get_rlm_searchable_models()
    .into_iter()
    .find(|model| model.provider == provider && &*model.id == id)
  else {
    return Ok(());
  };
  let supported = registry_thinking_levels(model);
  let Some(requested) = ModelThinkingLevel::parse(level) else {
    return Ok(());
  };
  if supported.contains(&requested) {
    return Ok(());
  }
  let levels = supported
    .iter()
    .map(|level| level.wire_name())
    .collect::<Vec<_>>()
    .join(", ");
  bail!(
        "Requested thinking level \"{level}\" is not supported by model \"{selector}\"; supported levels: {levels}"
    );
}

#[must_use]
pub fn compact_rlm_text(text: &str) -> String {
  crate::types::compact_preview([text], ANSWER_PREVIEW_MAX_CHARS)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::model_allowlist::DaemonAllowlist;
  use serde_json::json;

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
    let resolved = resolve_child_model(
      dir.path(),
      None,
      Some("test-provider/glm-5.3"),
      "subagent",
      &DaemonAllowlist::Unrestricted,
    )
    .unwrap();
    assert_eq!(resolved, "test-provider/glm-5.3");
    let resolved = resolve_child_model(
      dir.path(),
      Some("Test-Provider/GLM-5.3"),
      Some("test-provider/glm-5.3"),
      "subagent",
      &DaemonAllowlist::Unrestricted,
    )
    .unwrap();
    assert_eq!(resolved, "test-provider/glm-5.3");
    let resolved = resolve_child_model(
      dir.path(),
      Some("test-provider/glm-5.3-turbo"),
      Some("test-provider/glm-5.3"),
      "subagent",
      &DaemonAllowlist::Unrestricted,
    )
    .unwrap();
    assert_eq!(resolved, "test-provider/glm-5.3-turbo");
    let resolved = resolve_child_model(
      dir.path(),
      Some("glm-5.3-turbo"),
      Some("test-provider/glm-5.3"),
      "subagent",
      &DaemonAllowlist::Unrestricted,
    )
    .unwrap();
    assert_eq!(resolved, "test-provider/glm-5.3-turbo");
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
    let error = resolve_child_model(
      dir.path(),
      Some("test-provider/glm-5.3"),
      None,
      "subagent",
      &allow,
    )
    .unwrap_err();
    let refusal = error
      .downcast_ref::<eukhe_core::models::ModelAllowlistRefusal>()
      .expect("typed refusal");
    assert_eq!(refusal.selector, "test-provider/glm-5.3");
    assert!(
      error
        .to_string()
        .contains("blocked by the daemon model allowlist"),
      "{error}"
    );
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
        .downcast_ref::<eukhe_core::models::ModelAllowlistRefusal>()
        .is_some(),
      "{error}"
    );
    let resolved = resolve_child_model(
      dir.path(),
      Some("test-provider/glm-5.3"),
      None,
      "subagent",
      &crate::model_allowlist::DaemonAllowlist::Allowed(vec!["test-provider/*".to_string()]),
    )
    .unwrap();
    assert_eq!(resolved, "test-provider/glm-5.3");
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
    assert!(
      message.contains("close matches: \"test-provider/glm-5.3\""),
      "{message}"
    );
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
    assert_thinking_supported(dir.path(), Some("off"), "test-provider/glm-5.3").unwrap();
    let error =
      assert_thinking_supported(dir.path(), Some("high"), "test-provider/glm-5.3").unwrap_err();
    assert_eq!(
            error.to_string(),
            "Requested thinking level \"high\" is not supported by model \"test-provider/glm-5.3\"; supported levels: off"
        );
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
}
