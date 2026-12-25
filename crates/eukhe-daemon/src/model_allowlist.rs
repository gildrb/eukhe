use anyhow::Result;
use std::path::Path;

use eukhe_core::models::ModelAllowlistRefusal;

/// The daemon allowlist's loaded state (settings `allowedModels`, global
/// scope). A security guardrail fails CLOSED: a settings document that
/// could not be loaded is an unknown policy, never an unrestricted one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DaemonAllowlist {
  /// No `allowedModels` configured: unrestricted (TS parity).
  Unrestricted,
  /// The configured patterns.
  Allowed(Vec<String>),
  /// The global settings document could not be loaded (lock contention,
  /// read, or parse failure): the configured policy is unknown, so every
  /// resolution fails loudly instead of bypassing it.
  Unreadable(String),
}

/// Load the daemon allowlist state (settings `allowedModels`, global
/// scope).
pub(crate) fn load(cwd: &Path, agent_dir: &Path) -> DaemonAllowlist {
  from_settings(&eukhe_core::settings::SettingsManager::create(
    cwd, agent_dir,
  ))
}

/// The allowlist state of already-loaded settings (callers that read
/// other keys from the same document load it once).
pub(crate) fn from_settings(settings: &eukhe_core::settings::SettingsManager) -> DaemonAllowlist {
  // Only a global document that failed to load is an unknown policy; a
  // setting-level error (a relative `trustedProjects` entry) is not.
  if let Some(error) = settings.global_load_error() {
    return DaemonAllowlist::Unreadable(error.to_string());
  }
  if let Some(patterns) = settings.get_allowed_models() {
    DaemonAllowlist::Allowed(patterns)
  } else {
    let unreadable = settings.global_raw().and_then(|raw| {
      if !raw.is_object() {
        return Some("the global settings document is not a JSON object".to_string());
      }
      let malformed = match raw.get("allowedModels") {
        None | Some(serde_json::Value::Null) => false,
        Some(value) => value
          .as_array()
          .is_none_or(|items| items.iter().any(|item| item.as_str().is_none())),
      };
      malformed.then(|| "allowedModels is present but is not an array of strings".to_string())
    });
    if let Some(message) = unreadable {
      DaemonAllowlist::Unreadable(message)
    } else {
      DaemonAllowlist::Unrestricted
    }
  }
}

/// Enforce the allowlist on a resolved selector: `Ok(())` when allowed
/// (and when no allowlist is configured), the loud typed refusal for an
/// off-allowlist model, and a fail-closed error when the configured
/// policy could not be read.
pub(crate) fn assert_allowed(allowlist: &DaemonAllowlist, selector: &str) -> Result<()> {
  match allowlist {
    DaemonAllowlist::Unrestricted => Ok(()),
    DaemonAllowlist::Allowed(patterns) => {
      if eukhe_core::models::model_allowed(selector, patterns) {
        Ok(())
      } else {
        Err(
          ModelAllowlistRefusal {
            selector: selector.to_string(),
          }
          .into(),
        )
      }
    }
    DaemonAllowlist::Unreadable(error) => Err(anyhow::anyhow!(
      "The daemon model allowlist could not be read ({error}); \
             refusing to resolve model \"{selector}\" -- the daemon fails closed instead of \
             bypassing the configured allowedModels policy. Fix settings.json and retry."
    )),
  }
}

#[cfg(test)]
#[path = "model_allowlist_tests.rs"]
mod tests;
