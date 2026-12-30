mod ast;
mod candidate;
mod generate;
mod judge;
mod outputs;
mod runtime;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{ensure, Context, Result};

use crate::resources::settings::storage::{atomic_write_with, AtomicWriteOptions};
use crate::resources::settings::{SettingsError, SettingsScope, TrustLevel, CONFIG_DIR_NAME};
use crate::session::EukheSettings;
pub(crate) use ast::language;
use candidate::Rule;
use eukhe_platform::LockDir;
pub(crate) use generate::generate;
use judge::judge;
use outputs::outputs;
pub(crate) use runtime::extension;

fn project_rules(settings: &EukheSettings) -> (PathBuf, Option<SettingsError>) {
  let manager = settings.manager();
  let trust = manager.project_trust();
  let dir = trust
    .root(settings.cwd(), settings.agent_dir())
    .join(CONFIG_DIR_NAME)
    .join("rules");
  let withheld = (trust.level == TrustLevel::Untrusted).then(|| SettingsError {
    scope: SettingsScope::Project,
    message: trust.withheld(&format!(
      "did not load project rules from {}",
      dir.display()
    )),
  });
  (dir, withheld)
}

fn load(settings: &EukheSettings) -> Vec<Rule> {
  let mut rules = BTreeMap::new();
  let (project, withheld) = project_rules(settings);
  let global = settings.agent_dir().join("rules");
  let local = if let Some(error) = withheld {
    if project.is_dir() {
      settings.report([error]);
    }
    None
  } else {
    (project != global).then_some(project)
  };
  for dir in local.into_iter().chain([global]) {
    let entries = match fs::read_dir(&dir) {
      Ok(entries) => entries,
      Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
      Err(error) => {
        tracing::warn!(?dir, %error, "cannot discover stream rules");
        continue;
      }
    };
    let mut files: Vec<_> = entries
      .filter_map(|entry| {
        entry
          .inspect_err(|error| {
            tracing::warn!(?dir, %error, "cannot read rule directory entry");
          })
          .ok()
          .map(|item| item.path())
      })
      .filter(|path| path.extension().is_some_and(|ext| ext == "md") && path.is_file())
      .collect();
    files.sort_unstable();
    for path in files {
      match fs::read_to_string(&path)
        .map_err(anyhow::Error::from)
        .and_then(|text| Rule::from_markdown(&text))
      {
        Ok(rule) => {
          rules.entry(rule.name.clone()).or_insert(rule);
        }
        Err(error) => tracing::warn!(?path, %error, "skipping invalid stream rule"),
      }
    }
  }
  rules.into_values().collect()
}

fn save(dir: &Path, rule: &Rule) -> Result<PathBuf> {
  fs::create_dir_all(dir)?;
  let path = dir.join(format!("{}.md", rule.name));
  let _lock = LockDir::acquire(&path, Duration::from_secs(30))?;
  ensure!(
    !path.try_exists()? && !path.is_symlink(),
    "{} already exists; use --amend {}",
    path.display(),
    rule.name
  );
  atomic_write_with(&path, &rule.markdown(), AtomicWriteOptions { fsync: true })?;
  Ok(path)
}

fn amend(dir: &Path, rule: &Rule, previous: &str) -> Result<PathBuf> {
  let path = dir.join(format!("{}.md", rule.name));
  let _lock = LockDir::acquire(&path, Duration::from_secs(30))?;
  ensure!(
    !path.is_symlink()
      && fs::read_to_string(&path).with_context(|| path.display().to_string())? == previous,
    "{} changed during generation; amendment not saved",
    path.display()
  );
  atomic_write_with(&path, &rule.markdown(), AtomicWriteOptions { fsync: true })?;
  Ok(path)
}

#[cfg(test)]
mod tests;
