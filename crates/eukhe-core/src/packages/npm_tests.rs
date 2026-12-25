use super::*;

#[test]
fn npm_command_defaults_and_configuration() {
  let none: (&str, &[String]) = ("npm", &[]);
  assert_eq!(npm_command(None), none);
  assert_eq!(
    npm_command(Some(&["mise".to_owned(), "exec".to_owned()])),
    ("mise", &["exec".to_owned()][..])
  );
  assert_eq!(npm_command(Some(&[])), none);
}

#[test]
fn git_dependency_args_follow_npm_command_configuration() {
  assert_eq!(git_dependency_install_args(None), ["install", "--omit=dev"]);
  assert_eq!(
    git_dependency_install_args(Some(&["bunx".to_owned(), "npm".to_owned()])),
    ["install"]
  );
}

#[test]
fn install_paths_per_scope() {
  let cwd = Path::new("/work");
  let global_root = Path::new("/usr/lib/node_modules");
  let source = NpmSource {
    spec: "pkg".into(),
    name: "pkg".into(),
    pinned: false,
  };
  assert_eq!(
    npm_install_path(&source, SourceScope::User, cwd, global_root),
    PathBuf::from("/usr/lib/node_modules/pkg")
  );
  assert_eq!(
    npm_install_path(&source, SourceScope::Project, cwd, global_root),
    PathBuf::from("/work/.eukhe/npm/node_modules/pkg")
  );
  assert_eq!(
    npm_install_root(SourceScope::User, cwd, global_root),
    PathBuf::from("/usr/lib")
  );
}

#[test]
fn reads_installed_version() {
  let dir = tempfile::tempdir().unwrap();
  std::fs::write(
    dir.path().join("package.json"),
    r#"{"name":"pkg","version":"1.2.3"}"#,
  )
  .unwrap();
  assert_eq!(installed_npm_version(dir.path()).as_deref(), Some("1.2.3"));
  assert_eq!(installed_npm_version(&dir.path().join("missing")), None);
}
