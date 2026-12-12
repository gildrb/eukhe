//! Complaint-derived corrections, discovered afresh for each generation.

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

use crate::platform::LockDir;
use crate::settings::storage::{atomic_write_with, AtomicWriteOptions};
use candidate::Rule;
pub(super) use generate::generate;
use judge::judge;
use outputs::outputs;
pub(super) use runtime::extension;

fn load(cwd: &Path, agent_dir: &Path) -> Vec<Rule> {
    let mut rules = BTreeMap::new();
    let project = cwd.join(".eukhe/rules");
    let global = agent_dir.join("rules");
    for dir in std::iter::once(&project).chain((project != global).then_some(&global)) {
        let entries = match fs::read_dir(dir) {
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
