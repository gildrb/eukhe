use std::path::Path;

use anyhow::{anyhow, bail, Result};
use eukhe_ai::models::registry_thinking_levels;
use eukhe_core::durable::fallback;
use eukhe_core::kernel::rlm_runtime::{resolve_rlm_catalog_reference, RlmModelInfo};
use eukhe_core::models::roles::role_model;
use eukhe_types::ai::Model;
use eukhe_types::ai::ModelThinkingLevel;
use eukhe_types::model_roles::ModelRole;

/// The report of a spawn that found no model: no reference, no parent
/// model, and no configured model whose provider has credentials.
const NO_CHILD_MODEL: &str = "No model for the child: no model was named, the parent has none, and no configured model has a provider with credentials.";
/// Cap on the answer preview handed to the parent model (TS `compactRlmText`).
pub const ANSWER_PREVIEW_MAX_CHARS: usize = 160;

/// The model catalog the RLM surface resolves against: the same
/// credential-backed list `rlm.find_models` searches (the worker-style
/// registry construction).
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

/// Resolve the child model reference, then enforce the daemon
/// `allowedModels` allowlist on the resolved selector (an inherited parent
/// model included): a model outside the allowlist fails loudly with the
/// typed refusal — never a fallback — so `rlm.spawn` refuses instead of
/// landing a child on a model the daemon may not resolve to.
///
/// # Errors
///
/// Returns an error when the child model reference cannot be resolved
/// (no model selected, or the reference matches no catalog model —
/// the TS unavailable-model error), or when the resolved selector is
/// outside the allowlist (the typed refusal).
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

/// What a child spawned without a `model` reference runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnpinnedChildModel {
  /// A subagent: the subagent role's model (`subagentDefaultModel`, else
  /// `modelRoles.all`) when set, else the parent's model.
  SubagentDefault,
  /// Main's worker (`workerModel` unset): the parent's model.
  Parent,
}

/// [`resolve_child_model`] with the settings document of `cwd` read once:
/// the `allowedModels` gate, and for [`UnpinnedChildModel::SubagentDefault`]
/// the subagent role's reference (`subagentDefaultModel`, else
/// `modelRoles.all`) a spawn without `model` resolves, else the parent's
/// model, else, with no parent model, the first configured model
/// ([`first_configured_model`]). The settings read is a synchronous file
/// read (callers on an async path run it on the blocking pool).
///
/// # Errors
///
/// The [`resolve_child_model`] errors, for the reference the setting
/// supplied too (a configured default outside the catalog fails loudly
/// rather than silently inheriting the parent's model).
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

/// The model a child with no reference and no parent model runs on: the
/// first model the user configured to do the work
/// ([`fallback::configured_references`]: the `enabledModels` scope, then
/// the work roles' models) whose provider has credentials and that the
/// allowlist allows.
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

/// The TS `_resolveRlmSubagentModel` resolution before the allowlist gate.
/// `None` inherits the parent model; a reference resolves exactly like
/// the TS: parent equality first, then an exact catalog selector, then a
/// unique short-form match, else the TS unavailable-model error.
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

/// A requested thinking level must be supported by the resolved model (the
/// TS spawn-time check). A model outside the local catalog (a scripted
/// verification model) cannot be checked and passes.
///
/// # Errors
///
/// Returns an error when the resolved model's supported levels do not
/// include the requested level (the message lists the supported levels);
/// the unchecked cases — no level, an unsplit selector, an unknown level
/// name, an out-of-catalog model — pass.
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

/// Collapse whitespace and cap at the roster limit (TS `compactRlmText`).
#[must_use]
pub fn compact_rlm_text(text: &str) -> String {
  crate::types::compact_preview([text], ANSWER_PREVIEW_MAX_CHARS)
}

#[cfg(test)]
#[path = "rlm_child_model_tests.rs"]
mod tests;
