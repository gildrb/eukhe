use std::path::{Path, PathBuf};

use eukhe_bend::rules::config;
use serde_json::{Map, Value};

use super::manager::SettingsError;
use super::storage::{SettingsScope, SettingsStorage, CONFIG_DIR_NAME};
use super::types::Settings;

/// Whether the project scope may set every key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustLevel {
  /// The project directory equals or sits under a global
  /// `trustedProjects` entry.
  Trusted,
  /// Every other project, including storage without a project directory.
  Untrusted,
}

/// The trust decision for one settings load, with what it withheld.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTrust {
  pub level: TrustLevel,
  /// The project directory the decision is about (`None` for storage
  /// without one, such as the in-memory store).
  pub project_dir: Option<PathBuf>,
  /// The global settings document, for the fix hint.
  pub global_settings_path: Option<PathBuf>,
  /// Project keys (wire names) that were present and not applied.
  pub ignored_keys: Vec<String>,
}

impl ProjectTrust {
  /// The one user-facing warning naming everything the project scope did
  /// not get to apply: the ignored keys plus the project Python skills
  /// kept out of the kernel. `None` when nothing was withheld.
  #[must_use]
  pub fn warning(&self, withheld_python_skills: &[String]) -> Option<String> {
    if self.ignored_keys.is_empty() && withheld_python_skills.is_empty() {
      return None;
    }
    let global = self.global_settings_path.as_ref().map_or_else(
      || "the global settings".to_string(),
      |path| path.display().to_string(),
    );
    match self.level {
      TrustLevel::Trusted => Some(format!(
        "Project settings {} ignored: only {global} can set them.",
        self.ignored_keys.join(", ")
      )),
      TrustLevel::Untrusted => {
        let mut withheld = Vec::new();
        if !self.ignored_keys.is_empty() {
          withheld.push(format!(
            "ignored project settings {}",
            self.ignored_keys.join(", ")
          ));
        }
        if !withheld_python_skills.is_empty() {
          withheld.push(format!(
            "did not load project Python skills {}",
            withheld_python_skills.join(", ")
          ));
        }
        let project = self.project_dir.as_ref().map_or_else(
          || "the project directory".to_string(),
          |path| path.display().to_string(),
        );
        Some(format!(
                    "Project is not trusted: {}. To allow them, add {project} to trustedProjects in {global}.",
                    withheld.join("; ")
                ))
      }
    }
  }
}

/// Decide the project's trust from the global `trustedProjects` list (the
/// value of the global layer, `trusted`) and derive the effective project
/// scope from the project document. Non-absolute entries are recorded as
/// global-scope errors and never match.
pub(super) fn apply_project_trust(
  storage: &dyn SettingsStorage,
  trusted: &[String],
  project_document: &Settings,
  errors: &mut Vec<SettingsError>,
) -> (Settings, ProjectTrust) {
  let mut trusted_roots = Vec::new();
  for entry in trusted {
    let path = Path::new(entry);
    if !path.is_absolute() {
      errors.push(SettingsError {
                scope: SettingsScope::Global,
                message: format!(
                    "trustedProjects entry \"{entry}\" is not an absolute path; it does not trust any project"
                ),
            });
      continue;
    }
    // A missing directory trusts nothing (it cannot contain the cwd).
    trusted_roots.extend(path.canonicalize().ok());
  }
  let global_dir = storage
    .global_location()
    .and_then(Path::parent)
    .and_then(|dir| dir.canonicalize().ok());
  let shares_global_document = storage
    .project_dir()
    .and_then(|dir| dir.join(CONFIG_DIR_NAME).canonicalize().ok())
    .is_some_and(|config_dir| Some(config_dir) == global_dir);
  let canonical_dir = storage.project_dir().map(Path::canonicalize);
  let (level, project_dir) = match canonical_dir {
    Some(Ok(dir)) => {
      let level =
        if shares_global_document || trusted_roots.iter().any(|root| dir.starts_with(root)) {
          TrustLevel::Trusted
        } else {
          TrustLevel::Untrusted
        };
      (level, Some(dir))
    }
    Some(Err(_)) => (
      TrustLevel::Untrusted,
      storage.project_dir().map(Path::to_path_buf),
    ),
    None => (TrustLevel::Untrusted, None),
  };
  let (project, mut ignored_keys) = effective_project(project_document, level);
  if shares_global_document {
    ignored_keys.clear();
  }
  let trust = ProjectTrust {
    level,
    project_dir,
    global_settings_path: storage.global_location().map(Path::to_path_buf),
    ignored_keys,
  };
  (project, trust)
}

/// The project scope that applies at a trust level, plus the names of the
/// present keys it did not apply, as the compiled core decides from the
/// document's leaves (`config::project`; `bend/config.bend` names what each
/// key is). Untrusted, only the preferences apply: a key that runs or
/// installs code, routes a credential, moves where sessions live, raises a
/// limit, or that no rule names is withheld. A global-only key
/// (`trustedProjects`, `gateway`, `ssh`) never applies from a project.
/// Every other `CvarScope::Global` cvar the model may apply is masked by
/// the cvar layer, which reads it from the global settings alone; for it
/// the core decides only the warning (`laws/config.bend` A1). A
/// document the core cannot read (a key past the wire's bounds) applies
/// nothing and is named whole.
pub(super) fn effective_project(document: &Settings, level: TrustLevel) -> (Settings, Vec<String>) {
  let mut keys = Vec::new();
  if let Ok(Value::Object(fields)) = serde_json::to_value(document) {
    project_leaves(fields, &mut Vec::new(), &mut keys);
  }
  let trust = if level == TrustLevel::Trusted {
    config::Trust::Trusted
  } else {
    config::Trust::Untrusted
  };
  let refused = |error: String| {
    (
      Settings::default(),
      vec![format!("the whole project document ({error})")],
    )
  };
  config::project(trust, keys).map_or_else(
    |error| refused(error.to_string()),
    |(kept, withheld)| {
      let mut applied = Map::new();
      for (path, value) in kept {
        put_leaf(&mut applied, &path, value);
      }
      serde_json::from_value(Value::Object(applied)).map_or_else(
        |error| refused(error.to_string()),
        |project| (project, withheld),
      )
    },
  )
}

/// Put `value` at `path` of `object`, making the objects on the way (the
/// leaves of one document never sit under one another).
fn put_leaf(object: &mut Map<String, Value>, path: &[String], value: Value) {
  match path {
    [] => {}
    [name] => {
      object.insert(name.clone(), value);
    }
    [name, rest @ ..] => {
      if let Value::Object(child) = object
        .entry(name.clone())
        .or_insert_with(|| Value::Object(Map::new()))
      {
        put_leaf(child, rest, value);
      }
    }
  }
}

/// The leaves of a project document under `path`, each its path (the key
/// names from the top) and its value: a value that is not an object, or
/// an empty object; an unset (`null`) value is none.
fn project_leaves(
  fields: Map<String, Value>,
  path: &mut Vec<String>,
  leaves: &mut Vec<(Vec<String>, Value)>,
) {
  for (name, value) in fields {
    path.push(name);
    match value {
      Value::Null => {}
      Value::Object(children) if !children.is_empty() => {
        project_leaves(children, path, leaves);
      }
      leaf @ (Value::Object(_)
      | Value::Bool(_)
      | Value::Number(_)
      | Value::String(_)
      | Value::Array(_)) => {
        leaves.push((path.clone(), leaf));
      }
    }
    path.pop();
  }
}

#[cfg(test)]
#[path = "trust_tests.rs"]
mod tests;
