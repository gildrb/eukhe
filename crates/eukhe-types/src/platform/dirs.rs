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
mod tests {
  use super::*;
  use std::sync::Mutex;

  static ENV_LOCK: Mutex<()> = Mutex::new(());

  fn with_env(names: &[(&str, Option<&str>)], body: impl FnOnce()) {
    let _guard = ENV_LOCK
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    let previous: Vec<(&str, Option<std::ffi::OsString>)> = names
      .iter()
      .map(|(name, _)| (*name, std::env::var_os(name)))
      .collect();
    for (name, value) in names {
      match value {
        Some(value) => std::env::set_var(name, value),
        None => std::env::remove_var(name),
      }
    }
    body();
    for (name, value) in previous {
      match value {
        Some(value) => std::env::set_var(name, value),
        None => std::env::remove_var(name),
      }
    }
  }

  #[test]
  fn agent_dir_env_override_expands_tilde() {
    with_env(
      &[
        ("HOME", Some("/home/tester")),
        ("EUKHE_CODING_AGENT_DIR", Some("~/state")),
      ],
      || {
        assert_eq!(agent_dir(), Some(PathBuf::from("/home/tester/state")));
      },
    );
  }

  #[test]
  fn agent_dir_env_override_passthrough() {
    with_env(
      &[
        ("HOME", None),
        ("EUKHE_CODING_AGENT_DIR", Some("/opt/state")),
      ],
      || {
        assert_eq!(agent_dir(), Some(PathBuf::from("/opt/state")));
      },
    );
  }

  #[test]
  fn work_root_is_the_agent_dir_sibling() {
    assert_eq!(
      [
        work_root_of(Path::new("/home/tester/.eukhe")),
        work_root_of(Path::new("/opt/state/")),
        work_root_of(Path::new("/")),
      ],
      [
        Some(PathBuf::from("/home/tester/.eukhe-work")),
        Some(PathBuf::from("/opt/state-work")),
        None,
      ]
    );
  }

  #[test]
  fn work_root_follows_the_agent_dir_override() {
    with_env(
      &[
        ("HOME", Some("/home/tester")),
        ("EUKHE_CODING_AGENT_DIR", Some("~/state")),
      ],
      || {
        assert_eq!(work_root(), Some(PathBuf::from("/home/tester/state-work")));
      },
    );
  }

  #[test]
  fn agent_dir_default_under_home() {
    with_env(
      &[
        ("HOME", Some("/home/tester")),
        ("EUKHE_CODING_AGENT_DIR", None),
      ],
      || {
        assert_eq!(agent_dir(), Some(PathBuf::from("/home/tester/.eukhe")));
      },
    );
  }

  #[test]
  fn agent_dir_without_home_is_none() {
    with_env(&[("HOME", None), ("EUKHE_CODING_AGENT_DIR", None)], || {
      assert_eq!(agent_dir(), None);
    });
  }

  #[test]
  fn home_dir_follows_home() {
    with_env(&[("HOME", Some("/home/tester"))], || {
      assert_eq!(home_dir(), Some(PathBuf::from("/home/tester")));
    });
  }

  #[test]
  fn home_dir_unset_is_none() {
    with_env(&[("HOME", None)], || {
      assert_eq!(home_dir(), None);
    });
  }

  #[test]
  fn home_dir_empty_is_none() {
    with_env(&[("HOME", Some(""))], || {
      assert_eq!(home_dir(), None);
    });
  }
}
