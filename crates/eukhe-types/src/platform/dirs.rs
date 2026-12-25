use std::path::{Path, PathBuf};

/// The user's home directory, Node `os.homedir()` semantics.
/// `HOME` when set and non-empty (matching the TS
/// `process.env.HOME || homedir()` order). `None` means no home resolved;
/// the per-call-site fallback replaces the TS `os.homedir()` throw.
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
  std::env::var_os("HOME")
    .filter(|home| !home.is_empty())
    .map(PathBuf::from)
}

/// `EUKHE_CODING_AGENT_DIR`: the agent state directory override (a
/// wire-internal identifier kept byte-compatible with the TS product).
pub const ENV_AGENT_DIR: &str = "EUKHE_CODING_AGENT_DIR";

/// The user's agent state directory under the home directory. eukhe keeps
/// its state apart from an installed Eukhe (`.eukhe`): its own
/// settings, sessions, daemon, kernel venv, and chat memory. Project-local
/// configuration stays `<project>/.eukhe`.
pub const AGENT_DIR_NAME: &str = ".eukhe";

/// The directory under the agent dir that holds the daemon's and workers' sockets (macOS) and their locks.
pub const RUN_DIR_NAME: &str = "run";

/// The agent state directory (TS `getAgentDir`): the env override with a
/// leading `~`/`~/` expanded against [`home_dir`], else `<home>/.eukhe`.
/// `None` when no override is set and the home directory does not resolve
/// (each caller owns its fallback).
#[must_use]
pub fn agent_dir() -> Option<PathBuf> {
  if let Some(dir) = std::env::var_os(ENV_AGENT_DIR).filter(|dir| !dir.is_empty()) {
    return Some(expand_tilde(&dir.to_string_lossy()));
  }
  home_dir().map(|home| home.join(AGENT_DIR_NAME))
}

/// The work root of `agent_dir`: copies and snapshots of agents' work (child workspaces, check copies, kernel snapshots), beside the agent state directory and outside it (`<agent dir>-work`, `~/.eukhe-work` by default). `None` when `agent_dir` has no file name.
#[must_use]
pub fn work_root_of(agent_dir: &Path) -> Option<PathBuf> {
  let mut name = agent_dir.file_name()?.to_os_string();
  name.push("-work");
  Some(agent_dir.with_file_name(name))
}

/// [`work_root_of`] the [`agent_dir`]. `None` when [`agent_dir`] is `None` or has no file name.
#[must_use]
pub fn work_root() -> Option<PathBuf> {
  work_root_of(&agent_dir()?)
}

/// Expand a leading `~`/`~/` against [`home_dir`]; other values pass
/// through (TS `expandTildePath`: `~foo` is not an expansion).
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
