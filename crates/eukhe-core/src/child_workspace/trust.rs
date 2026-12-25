use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

pub(super) const TRUSTED_CONFIG_PATHS: &str = "MISE_TRUSTED_CONFIG_PATHS";

pub(super) const MISE: &str = "mise";

const SHOW_TIMEOUT: Duration = Duration::from_secs(10);

#[must_use]
pub(super) fn config_root(path: &Path) -> Option<PathBuf> {
  let names: Vec<&OsStr> = path
    .components()
    .map(|part| match part {
      Component::Normal(name) => Some(name),
      Component::Prefix(_) | Component::RootDir | Component::CurDir | Component::ParentDir => None,
    })
    .collect::<Option<_>>()?;
  let (file, dirs) = names.split_last()?;
  let file = file.to_str()?;
  let root = match (dirs, file) {
    ([root @ .., config, mise, conf], _)
      if *config == ".config" && *mise == "mise" && *conf == "conf.d" && is_toml(file) =>
    {
      root
    }
    ([root @ .., config, mise], "config.toml" | "config.local.toml")
      if *config == ".config" && *mise == "mise" =>
    {
      root
    }
    ([root @ .., config], "mise.toml") if *config == ".config" => root,
    ([root @ .., mise], "config.toml" | "config.local.toml")
      if *mise == "mise" || *mise == ".mise" =>
    {
      root
    }
    (_, file) if is_root_config(file) => dirs,
    _ => return None,
  };
  Some(root.iter().collect())
}

fn is_toml(name: &str) -> bool {
  Path::new(name)
    .extension()
    .is_some_and(|extension| extension == "toml")
}

fn is_root_config(name: &str) -> bool {
  let bare = name.strip_prefix('.').unwrap_or(name);
  bare
    .strip_prefix("mise")
    .and_then(|rest| rest.strip_suffix(".toml"))
    .is_some_and(|middle| middle.is_empty() || (middle.len() > 1 && middle.starts_with('.')))
}

#[must_use]
pub(super) fn trusted_dirs(show: &str, home: Option<&Path>) -> BTreeSet<PathBuf> {
  show
    .lines()
    .filter_map(|line| line.trim().rsplit_once(": "))
    .filter(|(_, status)| *status == "trusted")
    .filter_map(|(dir, _)| match (dir.strip_prefix('~'), home) {
      (Some(rest), Some(home)) => Some(home.join(rest.trim_start_matches('/'))),
      (Some(_), None) => None,
      (None, _) => Some(PathBuf::from(dir)),
    })
    .collect()
}

#[tracing::instrument(level = "debug", skip(paths))]
pub(super) async fn carried(
  program: &OsStr,
  parent: &Path,
  tree: &Path,
  paths: &BTreeSet<PathBuf>,
) -> Vec<PathBuf> {
  let mut roots: BTreeMap<PathBuf, Vec<&PathBuf>> = BTreeMap::new();
  for path in paths {
    if let Some(root) = config_root(path) {
      roots.entry(root).or_default().push(path);
    }
  }
  let home = std::env::var_os("HOME").map(PathBuf::from);
  let mut carried = Vec::new();
  for (root, files) in roots {
    let dir = parent.join(&root);
    let Some(show) = show(program, &dir).await else {
      continue;
    };
    let trusted = trusted_dirs(&show, home.as_deref());
    if trusted.iter().any(|trusted| same_dir(trusted, &dir)) {
      carried.extend(files.into_iter().map(|file| tree.join(file)));
    }
  }
  carried
}

fn same_dir(a: &Path, b: &Path) -> bool {
  a == b
    || matches!(
        (a.canonicalize(), b.canonicalize()),
        (Ok(a), Ok(b)) if a == b
    )
}

async fn show(program: &OsStr, dir: &Path) -> Option<String> {
  let output = Command::new(program)
    .args(["trust", "--show"])
    .current_dir(dir)
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .kill_on_drop(true)
    .output();
  match tokio::time::timeout(SHOW_TIMEOUT, output).await {
    Ok(Ok(output)) if output.status.success() => {
      Some(String::from_utf8_lossy(&output.stdout).into_owned())
    }
    Ok(Ok(output)) => {
      tracing::debug!(dir = %dir.display(), status = %output.status, "mise trust --show failed: the copy carries no trust");
      None
    }
    Ok(Err(error)) => {
      tracing::debug!(dir = %dir.display(), %error, "mise did not run: the copy carries no trust");
      None
    }
    Err(_elapsed) => {
      tracing::warn!(dir = %dir.display(), "mise trust --show overran: the copy carries no trust");
      None
    }
  }
}

#[must_use]
pub(super) fn trusted_value(trusted: &[PathBuf], inherited: Option<&OsStr>) -> Option<String> {
  if trusted.is_empty() {
    return None;
  }
  let mut parts: Vec<String> = trusted
    .iter()
    .map(|path| path.to_string_lossy().into_owned())
    .collect();
  if let Some(inherited) = inherited.filter(|value| !value.is_empty()) {
    parts.push(inherited.to_string_lossy().into_owned());
  }
  Some(parts.join(":"))
}
