use std::path::Path;

use anyhow::{anyhow, bail, Result};
use eukhe_ai::models::registry_thinking_levels;
use eukhe_core::execution::kernel::rlm_runtime::{resolve_rlm_catalog_reference, RlmModelInfo};
use eukhe_core::providers::models::roles::role_model;
use eukhe_core::session::fallback;
use eukhe_types::ai::Model;
use eukhe_types::ai::ModelThinkingLevel;
use eukhe_types::model_roles::ModelRole;

const NO_CHILD_MODEL: &str = "No model for the child: no model was named, the parent has none, and no configured model has a provider with credentials.";
pub const ANSWER_PREVIEW_MAX_CHARS: usize = 160;

#[must_use]
pub fn catalog_models(agent_dir: &Path) -> Vec<RlmModelInfo> {
  let registry = crate::commands::state_getters::worker_model_registry(agent_dir);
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
  let settings = eukhe_core::resources::settings::SettingsManager::create(cwd, agent_dir);
  let allowlist = crate::model_allowlist::from_settings(&settings);
  let reference = reference
    .map(str::to_string)
    .or_else(|| match unpinned {
      UnpinnedChildModel::SubagentDefault => {
        role_model(settings.cvars(), ModelRole::Subagent).selector
      }
      UnpinnedChildModel::Parent => None,
    })
    .or_else(|| {
      if parent_model.is_some() {
        None
      } else {
        first_configured_model(agent_dir, &settings, &allowlist)
      }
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
  settings: &eukhe_core::resources::settings::SettingsManager,
  allowlist: &crate::model_allowlist::DaemonAllowlist,
) -> Option<String> {
  let registry = crate::commands::state_getters::worker_model_registry(agent_dir);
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
    crate::commands::state_getters::worker_model_registry(agent_dir)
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
  let registry = crate::commands::state_getters::worker_model_registry(agent_dir);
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
mod tests;
