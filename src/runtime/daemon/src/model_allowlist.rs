use anyhow::Result;
use std::path::Path;

use eukhe_core::providers::models::ModelAllowlistRefusal;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DaemonAllowlist {
  Unrestricted,
  Allowed(Vec<String>),
  Unreadable(String),
}

pub(crate) fn load(cwd: &Path, agent_dir: &Path) -> DaemonAllowlist {
  from_settings(&eukhe_core::resources::settings::SettingsManager::create(
    cwd, agent_dir,
  ))
}

pub(crate) fn from_settings(
  settings: &eukhe_core::resources::settings::SettingsManager,
) -> DaemonAllowlist {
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

pub(crate) fn assert_allowed(allowlist: &DaemonAllowlist, selector: &str) -> Result<()> {
  match allowlist {
    DaemonAllowlist::Unrestricted => Ok(()),
    DaemonAllowlist::Allowed(patterns) => {
      if eukhe_core::providers::models::model_allowed(selector, patterns) {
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
mod tests;
