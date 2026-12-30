use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context};

use super::toolchain;
use crate::resources::settings::{project_root, SettingsManager, TrustLevel, CONFIG_DIR_NAME};

pub(crate) const LOCK_FILE: &str = "requirements-kernel.txt";
const PROJECT_LOCK_HEADER: &str = "\
# This project's kernel package lock, written by `eukhe kernel lock <package>`.
# The Python kernel installs these exact versions, checked against these
# hashes, the first time a cell imports them. Commit this file.
";

#[must_use]
pub fn project_lock_path(cwd: &Path) -> PathBuf {
  let agent = eukhe_platform::agent_dir().unwrap_or_else(|| cwd.join(CONFIG_DIR_NAME));
  let root = project_root(cwd, &agent);
  root.join(CONFIG_DIR_NAME).join(LOCK_FILE)
}

pub(super) fn trusted_project_lock(cwd: &Path, agent_dir: &Path) -> Option<PathBuf> {
  let manager = SettingsManager::create(cwd, agent_dir);
  let trust = manager.project_trust();
  (trust.level == TrustLevel::Trusted).then(|| {
    trust
      .root(cwd, agent_dir)
      .join(CONFIG_DIR_NAME)
      .join(LOCK_FILE)
  })
}

pub(crate) fn withheld_project_packages(
  trust: &crate::resources::settings::ProjectTrust,
) -> Option<String> {
  if trust.level == TrustLevel::Trusted {
    return None;
  }
  let lock = trust
    .project_dir
    .as_ref()?
    .join(CONFIG_DIR_NAME)
    .join(LOCK_FILE);
  lock.is_file().then(|| {
    trust.withheld(&format!(
      "did not load project kernel packages from {}",
      lock.display()
    ))
  })
}

fn normalize(name: &str) -> String {
  let mut normalized = String::with_capacity(name.len());
  let mut separator = false;
  for ch in name.chars() {
    if matches!(ch, '-' | '_' | '.') {
      separator = true;
      continue;
    }
    if separator && !normalized.is_empty() {
      normalized.push('-');
    }
    separator = false;
    normalized.extend(ch.to_lowercase());
  }
  normalized
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pinned {
  pub(crate) name: String,
  pub(crate) version: String,
  text: String,
}

pub(crate) fn parse_lock(text: &str) -> Vec<Pinned> {
  let mut pins: Vec<Pinned> = Vec::new();
  let mut open = false;
  for line in text.lines() {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
      continue;
    }
    if line.starts_with([' ', '\t']) {
      if let Some(pin) = pins.last_mut().filter(|_| open) {
        pin.text.push('\n');
        pin.text.push_str(line.trim_end());
      }
      continue;
    }
    let Some((name, rest)) = trimmed.split_once("==") else {
      open = false;
      continue;
    };
    let version = rest
      .split([' ', ';', '\\'])
      .next()
      .unwrap_or_default()
      .to_owned();
    pins.push(Pinned {
      name: normalize(name.trim()),
      version,
      text: line.trim_end().to_owned(),
    });
    open = true;
  }
  pins
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLockChange {
  pub lock: PathBuf,
  pub added: Vec<String>,
}

fn merge_project_lock(runtime: &str, project: &str, resolved: &str) -> (String, Vec<String>) {
  let in_runtime: Vec<String> = parse_lock(runtime)
    .into_iter()
    .map(|pin| pin.name)
    .collect();
  let mut pins: BTreeMap<(String, String), Pinned> = BTreeMap::new();
  let key = |pin: &Pinned| {
    let marker = pin.text.lines().next().unwrap_or_default().to_owned();
    (pin.name.clone(), marker)
  };
  for pin in parse_lock(project) {
    pins.insert(key(&pin), pin);
  }
  let before: Vec<String> = pins.keys().map(|(name, _)| name.clone()).collect();
  let mut added = Vec::new();
  for pin in parse_lock(resolved) {
    if in_runtime.contains(&pin.name) {
      continue;
    }
    if !before.contains(&pin.name) {
      added.push(format!("{} {}", pin.name, pin.version));
    }
    pins.insert(key(&pin), pin);
  }
  added.sort();
  added.dedup();
  let mut text = String::from(PROJECT_LOCK_HEADER);
  for pin in pins.values() {
    text.push_str(&pin.text);
    text.push('\n');
  }
  (text, added)
}

/// # Errors
pub async fn lock_project_packages(
  cwd: &Path,
  requirements: &[String],
  report: &(dyn Fn(&str) + Send + Sync),
) -> anyhow::Result<ProjectLockChange> {
  if requirements.is_empty() {
    bail!("name at least one package to lock");
  }
  let agent =
    eukhe_platform::agent_dir().context("Cannot locate user settings for project packages")?;
  let settings = SettingsManager::create(cwd, &agent);
  let trust = settings.project_trust();
  let project_lock = trust
    .root(cwd, &agent)
    .join(CONFIG_DIR_NAME)
    .join(LOCK_FILE);
  if trust.level == TrustLevel::Untrusted {
    let warning = trust.withheld("project kernel packages will not be installed");
    if project_lock.try_exists()?
      || project_lock.is_symlink()
      || project_lock.parent().is_some_and(Path::is_symlink)
    {
      bail!("Cannot use existing project constraints. {warning}");
    }
    report(&warning);
  }
  let runtime_lock = super::runtime_lock_file()?;
  let unwatched: toolchain::Reached = std::sync::Arc::new(|| {});
  let toolchain = toolchain::ensure(&runtime_lock, report, &unwatched).await?;
  let kernel_dir = toolchain::KernelDir::resolve()?;
  let token = uuid::Uuid::new_v4();
  let input = kernel_dir.path().join(format!("lock-{token}.in"));
  let output = kernel_dir.path().join(format!("lock-{token}.txt"));
  std::fs::write(&input, requirements.join("\n") + "\n")
    .with_context(|| format!("writing {}", input.display()))?;
  let mut args: Vec<OsString> = [
    "pip",
    "compile",
    "--no-config",
    "--universal",
    "--generate-hashes",
    "--no-header",
    "--no-annotate",
    "--only-binary",
    ":all:",
    "--python",
  ]
  .into_iter()
  .map(OsString::from)
  .collect();
  args.push(toolchain.python.clone().into_os_string());
  args.extend(["-c".into(), runtime_lock.clone().into_os_string()]);
  if trust.level == TrustLevel::Trusted && project_lock.is_file() {
    args.extend(["-c".into(), project_lock.clone().into_os_string()]);
  }
  args.extend([
    input.clone().into_os_string(),
    "-o".into(),
    output.clone().into_os_string(),
  ]);
  report(&format!("Resolving {}...", requirements.join(", ")));
  let compiled = toolchain::run_uv(&toolchain.uv, &args).await;
  let resolved = std::fs::read_to_string(&output);
  for scratch in [&input, &output] {
    let _best_effort = std::fs::remove_file(scratch);
  }
  compiled?;
  let resolved = resolved.context("reading uv's resolution")?;
  let runtime = std::fs::read_to_string(&runtime_lock)
    .with_context(|| format!("reading {}", runtime_lock.display()))?;
  let project = if trust.level == TrustLevel::Trusted {
    eukhe_platform::fs::missing(std::fs::read_to_string(&project_lock))
      .with_context(|| format!("reading {}", project_lock.display()))?
      .unwrap_or_default()
  } else {
    String::new()
  };
  let (text, added) = merge_project_lock(&runtime, &project, &resolved);
  if !added.is_empty() {
    if let Some(parent) = project_lock.parent() {
      std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let write = if trust.level == TrustLevel::Trusted {
      std::fs::write(&project_lock, text)
    } else {
      use std::io::Write;
      std::fs::File::create_new(&project_lock).and_then(|mut file| file.write_all(text.as_bytes()))
    };
    write.with_context(|| format!("writing {}", project_lock.display()))?;
  }
  Ok(ProjectLockChange {
    lock: project_lock,
    added,
  })
}

#[cfg(test)]
#[path = "lock_tests.rs"]
mod tests;
