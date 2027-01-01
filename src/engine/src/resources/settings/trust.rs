use std::path::{Path, PathBuf};

use eukhe_bend::rules::config;
use serde_json::{Map, Value};

use super::manager::SettingsError;
use super::storage::{SettingsScope, SettingsStorage, CONFIG_DIR_NAME};
use super::types::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustLevel {
  Trusted,
  Untrusted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTrust {
  pub level: TrustLevel,
  pub project_dir: Option<PathBuf>,
  pub global_settings_path: Option<PathBuf>,
  pub ignored_keys: Vec<String>,
}

impl ProjectTrust {
  pub(crate) fn root<'a>(&'a self, cwd: &Path, agent_dir: &Path) -> std::borrow::Cow<'a, Path> {
    self.project_dir.as_deref().map_or_else(
      || std::borrow::Cow::Owned(super::project_root(cwd, agent_dir)),
      std::borrow::Cow::Borrowed,
    )
  }

  pub(crate) fn withheld(&self, resource: &str) -> String {
    let project = self.project_dir.as_ref().map_or_else(
      || "the project directory".to_string(),
      |path| path.display().to_string(),
    );
    let global = self.global_settings_path.as_ref().map_or_else(
      || "the global settings".to_string(),
      |path| path.display().to_string(),
    );
    format!(
      "Project is not trusted: {resource}. To allow them, add {project} to trustedProjects in {global}."
    )
  }

  #[must_use]
  pub fn warning(&self, withheld_python_skills: &[String]) -> Option<String> {
    if self.ignored_keys.is_empty() && withheld_python_skills.is_empty() {
      return None;
    }
    match self.level {
      TrustLevel::Trusted => {
        let global = self.global_settings_path.as_ref().map_or_else(
          || "the global settings".to_string(),
          |path| path.display().to_string(),
        );
        Some(format!(
          "Project settings {} ignored: only {global} can set them.",
          self.ignored_keys.join(", ")
        ))
      }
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
        Some(self.withheld(&withheld.join("; ")))
      }
    }
  }
}

pub(super) fn apply_project_trust(
  storage: &dyn SettingsStorage,
  trusted: &[String],
  project_document: Value,
  errors: &mut Vec<SettingsError>,
) -> (Settings, ProjectTrust) {
  let (level, project_dir, shares_global_document) = project_level(storage, trusted, errors);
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

pub(super) fn project_level(
  storage: &dyn SettingsStorage,
  trusted: &[String],
  errors: &mut Vec<SettingsError>,
) -> (TrustLevel, Option<PathBuf>, bool) {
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
    match path.canonicalize() {
      Ok(root) => trusted_roots.push(root),
      Err(error) => errors.push(SettingsError {
        scope: SettingsScope::Global,
        message: format!(
          "trustedProjects entry \"{entry}\" cannot be resolved: {error}; it does not trust any project"
        ),
      }),
    }
  }
  let shares_global_document = storage.project_is_global()
    && storage
      .global_location()
      .and_then(Path::parent)
      .is_some_and(|global| {
        storage
          .project_dir()
          .is_some_and(|dir| dir.join(CONFIG_DIR_NAME) == global)
      });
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
  (level, project_dir, shares_global_document)
}

pub(super) fn effective_project(document: Value, level: TrustLevel) -> (Settings, Vec<String>) {
  let mut keys = Vec::new();
  if let Value::Object(fields) = document {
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
