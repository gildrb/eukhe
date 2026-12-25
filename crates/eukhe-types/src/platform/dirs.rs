use std::path::{Path, PathBuf};

#[must_use]
pub fn home_dir() -> Option<PathBuf> {
  std::env::var_os("HOME")
    .filter(|home| !home.is_empty())
    .map(PathBuf::from)
}

pub const ENV_AGENT_DIR: &str = "EUKHE_CODING_AGENT_DIR";

pub const AGENT_DIR_NAME: &str = ".eukhe";

pub const RUN_DIR_NAME: &str = "run";

#[must_use]
pub fn agent_dir() -> Option<PathBuf> {
  if let Some(dir) = std::env::var_os(ENV_AGENT_DIR).filter(|dir| !dir.is_empty()) {
    return Some(expand_tilde(&dir.to_string_lossy()));
  }
  home_dir().map(|home| home.join(AGENT_DIR_NAME))
}

#[must_use]
pub fn work_root_of(agent_dir: &Path) -> Option<PathBuf> {
  let mut name = agent_dir.file_name()?.to_os_string();
  name.push("-work");
  Some(agent_dir.with_file_name(name))
}

#[must_use]
pub fn work_root() -> Option<PathBuf> {
  work_root_of(&agent_dir()?)
}

#[must_use]
pub fn expand_tilde(path: &str) -> PathBuf {
  if let Some(rest) = path.strip_prefix("~/") {
    return home_dir().map_or_else(|| PathBuf::from(path), |home| home.join(rest));
  }
  if path == "~" {
    return home_dir().unwrap_or_else(|| PathBuf::from(path));
  }
  PathBuf::from(path)
}

#[cfg(test)]
#[path = "dirs_tests.rs"]
mod tests;
