use std::ffi::OsString;
use std::path::{Path, PathBuf};

use eukhe_platform::dirs::{expand_tilde, work_root_of, RUN_DIR_NAME};

use crate::providers::auth::AUTH_FILE_NAME;

pub const DASHBOARD_TOKEN_FILE: &str = "dashboard-token";

const AWS_FILE_ENV: [&str; 2] = ["AWS_SHARED_CREDENTIALS_FILE", "AWS_CONFIG_FILE"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateKind {
  AgentDir,
  RunDir,
  Credentials,
  WorkRoot,
  Executables,
  AutoStart,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatePart {
  pub kind: StateKind,
  pub path: PathBuf,
}

pub struct Install<'a> {
  pub agent_dir: &'a Path,
  pub home: Option<&'a Path>,
  pub executable: Option<&'a Path>,
  pub cwd: &'a Path,
  pub env: &'a dyn Fn(&str) -> Option<OsString>,
}

impl Install<'_> {
  fn env_path(&self, name: &str) -> Option<PathBuf> {
    let value = (self.env)(name).filter(|value| !value.is_empty())?;
    Some(self.cwd.join(expand_tilde(&value.to_string_lossy())))
  }
}

#[must_use]
pub fn state_list(install: &Install<'_>) -> Vec<StatePart> {
  let part = |kind, path| StatePart { kind, path };
  let agent_dir = install.agent_dir;
  let mut parts = vec![
    part(StateKind::AgentDir, agent_dir.to_path_buf()),
    part(StateKind::RunDir, agent_dir.join(RUN_DIR_NAME)),
    part(StateKind::Credentials, agent_dir.join(AUTH_FILE_NAME)),
    part(StateKind::Credentials, agent_dir.join(DASHBOARD_TOKEN_FILE)),
  ];
  if let Some(home) = install.home {
    parts.push(part(StateKind::Credentials, home.join(".aws")));
  }
  parts.extend(
    AWS_FILE_ENV
      .iter()
      .filter_map(|name| install.env_path(name))
      .map(|path| part(StateKind::Credentials, path)),
  );
  if let Some(work_root) = work_root_of(agent_dir) {
    parts.push(part(StateKind::WorkRoot, work_root));
  }
  if let Some(dir) = install.executable.and_then(Path::parent) {
    parts.push(part(StateKind::Executables, dir.to_path_buf()));
  }
  parts.extend(
    auto_start_dirs(install)
      .into_iter()
      .map(|path| part(StateKind::AutoStart, path)),
  );
  parts
}

#[cfg(target_os = "macos")]
fn auto_start_dirs(install: &Install<'_>) -> Vec<PathBuf> {
  install
    .home
    .map(|home| home.join("Library/LaunchAgents"))
    .into_iter()
    .collect()
}

#[cfg(not(target_os = "macos"))]
fn auto_start_dirs(install: &Install<'_>) -> Vec<PathBuf> {
  let config = install
    .env_path("XDG_CONFIG_HOME")
    .or_else(|| install.home.map(|home| home.join(".config")));
  config.map_or_default(|config| vec![config.join("systemd/user"), config.join("autostart")])
}

#[cfg(test)]
mod tests;
