//! RLM child model resolution and roster text helpers: the eukhe-daemon side of
//! the TS `_resolveRlmSubagentModel` (reference resolution against the
//! credential-backed catalog, with the TS unavailable-model error) and the
//! spawn-time thinking-support check, plus the roster text caps.

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use eukhe_ai::models::registry_thinking_levels;
use eukhe_core::durable::fallback;
use eukhe_core::kernel::rlm_runtime::{find_rlm_model_matches, RlmModelInfo};
use eukhe_core::models::roles::role_model;
use eukhe_types::ai::Model;
use eukhe_types::ai::ModelThinkingLevel;
use eukhe_types::model_roles::ModelRole;

/// Close matches listed in model-resolution errors (TS suggestion limit).
const MODEL_ERROR_SUGGESTION_LIMIT: usize = 3;
/// The report of a spawn that found no model: no reference, no parent
/// model, and no configured model whose provider has credentials.
const NO_CHILD_MODEL: &str = "No model for the child: no model was named, the parent has none, and no configured model has a provider with credentials.";
/// Cap on the answer preview handed to the parent model (TS `compactRlmText`).
pub const ANSWER_PREVIEW_MAX_CHARS: usize = 160;
const ELLIPSIS: &str = "...";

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
    let reference = reference.trim();
    let normalized = reference.to_lowercase();
    if let Some(parent) = parent_model {
        if parent.to_lowercase() == normalized {
            return Ok(parent.to_string());
        }
    }
    let candidates = catalog_models(agent_dir);
    let selector_of = |model: &RlmModelInfo| format!("{}/{}", model.provider, model.id);
    if let Some(exact) = candidates
        .iter()
        .find(|model| selector_of(model).to_lowercase() == normalized)
    {
        return Ok(selector_of(exact));
    }
    // Short form: the full selector ends with "/<reference>".
    let short_matches: Vec<&RlmModelInfo> = candidates
        .iter()
        .filter(|model| {
            selector_of(model)
                .to_lowercase()
                .ends_with(&format!("/{normalized}"))
        })
        .collect();
    match short_matches.len() {
        1 => return Ok(selector_of(short_matches[0])),
        0 => {
            if let Some(parent) = parent_model {
                if parent.to_lowercase().ends_with(&format!("/{normalized}")) {
                    return Ok(parent.to_string());
                }
            }
        }
        _ => {}
    }
    Err(model_unavailable_error(reference, target, &candidates))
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

/// Rejection message for an unresolved model reference (TS
/// `formatRlmModelUnavailableError`): the unavailability, the selector form,
/// and close matches so the caller can retry with a full selector.
fn model_unavailable_error(
    reference: &str,
    target: &str,
    candidates: &[RlmModelInfo],
) -> anyhow::Error {
    let base = format!(
        "Requested {target} model \"{reference}\" is unavailable, unauthenticated, or expired"
    );
    let hint =
        "selectors use the form \"provider/model-id\" (e.g. \"anthropic/claude-sonnet-4-5\")";
    let close_matches = find_rlm_model_matches(reference, candidates, MODEL_ERROR_SUGGESTION_LIMIT);
    if close_matches.is_empty() {
        anyhow!("{base}; {hint}")
    } else {
        let selectors = close_matches
            .iter()
            .map(|match_| format!("\"{}\"", match_.selector))
            .collect::<Vec<_>>()
            .join(", ");
        anyhow!("{base}; {hint}; close matches: {selectors}")
    }
}

/// Collapse whitespace and cap at the roster limit (TS `compactRlmText`).
#[must_use]
pub fn compact_rlm_text(text: &str) -> String {
    let compact: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    cap_text(&compact, ANSWER_PREVIEW_MAX_CHARS)
}

/// Whitespace-collapsed text capped at `max` chars with an ellipsis.
fn cap_text(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max - ELLIPSIS.len()).collect();
    format!("{}{}", kept.trim_end(), ELLIPSIS)
}

#[cfg(test)]
mod tests {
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
            .downcast_ref::<eukhe_core::models::ModelAllowlistRefusal>()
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
                .downcast_ref::<eukhe_core::models::ModelAllowlistRefusal>()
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
        // TS parity (4649 regression suite): a prefix reference lists close
        // matches, a reference matching nothing at all does not. The
        // reference prefixes the test catalog's provider, so it can never
        // resolve against real default-catalog models.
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
        let error = assert_thinking_supported(dir.path(), Some("high"), "test-provider/glm-5.3")
            .unwrap_err();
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
}
