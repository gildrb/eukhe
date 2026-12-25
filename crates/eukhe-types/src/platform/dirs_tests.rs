use super::*;
use std::sync::Mutex;

/// Environment mutations are process-global: every test takes this lock
/// and restores the previous values on exit.
static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Run `body` with the named variables set to the given values (`None`
/// removes them), restoring the previous state afterwards.
fn with_env(names: &[(&str, Option<&str>)], body: impl FnOnce()) {
  let _guard = ENV_LOCK
    .lock()
    .unwrap_or_else(std::sync::PoisonError::into_inner);
  let previous: Vec<(&str, Option<std::ffi::OsString>)> = names
    .iter()
    .map(|(name, _)| (*name, std::env::var_os(name)))
    .collect();
  for (name, value) in names {
    if let Some(value) = value {
      std::env::set_var(name, value);
    } else {
      std::env::remove_var(name);
    }
  }
  body();
  for (name, value) in previous {
    if let Some(value) = value {
      std::env::set_var(name, value);
    } else {
      std::env::remove_var(name);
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
