use super::*;

fn source_with_path(path: &str) -> GitSource {
  GitSource {
    repo: "https://h.io/user/repo".to_string(),
    host: "h.io".to_string(),
    path: path.to_string(),
    r#ref: None,
    pinned: false,
  }
}

#[test]
fn remove_refuses_paths_outside_the_install_root() {
  let root = tempfile::tempdir().unwrap();
  let cwd = root.path().join("project");
  let agent_dir = root.path().join("agent");
  let victim = cwd.join("victim");
  std::fs::create_dir_all(&victim).unwrap();
  let install_root = cwd.join(super::super::CONFIG_DIR_NAME).join("git");

  for path in ["../../../victim", victim.to_str().unwrap()] {
    let escaped = install_root.join("h.io").join(path);
    let error = remove_git(
      &source_with_path(path),
      SourceScope::Project,
      &cwd,
      &agent_dir,
    )
    .unwrap_err();
    assert_eq!(
      error.to_string(),
      format!(
        "git package path {} escapes install root {}",
        escaped.display(),
        install_root.display()
      )
    );
    assert!(victim.exists(), "{path}");
  }
}

#[test]
fn install_path_stays_below_the_install_root() {
  let root = tempfile::tempdir().unwrap();
  let agent_dir = root.path().join("agent");
  let path = git_install_path(
    &source_with_path("user/repo"),
    SourceScope::User,
    root.path(),
    &agent_dir,
  )
  .unwrap();
  assert_eq!(path, agent_dir.join("git").join("h.io").join("user/repo"));
}
