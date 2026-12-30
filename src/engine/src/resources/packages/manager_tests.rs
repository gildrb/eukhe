use super::*;

fn setup() -> (tempfile::TempDir, PackageManager) {
  let dir = tempfile::tempdir().unwrap();
  let agent_dir = dir.path().join("agent");
  let cwd = dir.path().join("cwd");
  std::fs::create_dir_all(&agent_dir).unwrap();
  std::fs::create_dir_all(&cwd).unwrap();
  let settings = SettingsManager::create(&cwd, &agent_dir);
  let manager = PackageManager::new(&cwd, &agent_dir, settings);
  (dir, manager)
}

fn read_settings(dir: &tempfile::TempDir) -> serde_json::Value {
  serde_json::from_str(
    &std::fs::read_to_string(dir.path().join("agent").join("settings.json")).unwrap(),
  )
  .unwrap()
}

fn make_pkg(dir: &tempfile::TempDir, relative: &str) -> std::path::PathBuf {
  let pkg = dir.path().join("cwd").join(relative);
  std::fs::create_dir_all(pkg.join("skills")).unwrap();
  std::fs::write(
    pkg.join("package.json"),
    r#"{"name":"pkg","version":"1.0.0"}"#,
  )
  .unwrap();
  pkg
}

#[test]
fn install_and_remove_local_round_trip() {
  let (dir, mut manager) = setup();
  make_pkg(&dir, "local-pkg");

  manager
    .install_and_persist("./local-pkg", UserOrProject::User)
    .unwrap();

  // Settings store the path relative to the agent dir.
  let settings = read_settings(&dir);
  assert_eq!(
    settings["packages"],
    serde_json::json!(["../cwd/local-pkg"])
  );

  // list shows the resolved install path.
  let configured = manager.list_configured_packages();
  assert_eq!(configured.len(), 1);
  assert_eq!(configured[0].source, "../cwd/local-pkg");
  assert_eq!(configured[0].scope, UserOrProject::User);
  assert!(!configured[0].filtered);
  assert_eq!(
    configured[0].installed_path.as_deref(),
    Some(dir.path().join("cwd").join("local-pkg").as_path())
  );

  // Remove by the equivalent absolute form and confirm the round trip.
  assert!(manager
    .remove_and_persist(
      &dir
        .path()
        .join("cwd")
        .join("local-pkg")
        .display()
        .to_string(),
      UserOrProject::User
    )
    .unwrap());
  assert_eq!(manager.list_configured_packages().len(), 0);
  assert_eq!(read_settings(&dir)["packages"], serde_json::json!([]));

  // Removing again is not a match.
  assert!(!manager
    .remove_and_persist("./local-pkg", UserOrProject::User)
    .unwrap());
}

#[test]
fn installing_missing_local_path_fails() {
  let (dir, mut manager) = setup();
  let error = manager
    .install_and_persist("./no-such-pkg", UserOrProject::User)
    .unwrap_err();
  assert_eq!(
    error.to_string(),
    format!(
      "Path does not exist: {}",
      dir.path().join("cwd").join("no-such-pkg").display()
    )
  );
  assert_eq!(manager.list_configured_packages().len(), 0);
}

#[test]
fn duplicate_installs_are_settings_noops() {
  let (dir, mut manager) = setup();
  make_pkg(&dir, "dup-pkg");
  manager
    .install_and_persist("./dup-pkg", UserOrProject::User)
    .unwrap();
  manager
    .install_and_persist("./dup-pkg", UserOrProject::User)
    .unwrap();
  let settings = read_settings(&dir);
  assert_eq!(settings["packages"].as_array().unwrap().len(), 1);
}

#[test]
fn project_scope_persists_against_project_settings_base() {
  let (dir, mut manager) = setup();
  make_pkg(&dir, "project-pkg");
  manager
    .install_and_persist("./project-pkg", UserOrProject::Project)
    .unwrap();
  let project = serde_json::from_str::<serde_json::Value>(
    &std::fs::read_to_string(
      dir
        .path()
        .join("cwd")
        .join(crate::resources::settings::CONFIG_DIR_NAME)
        .join("settings.json"),
    )
    .unwrap(),
  )
  .unwrap();
  assert_eq!(project["packages"], serde_json::json!(["../project-pkg"]));
  // Global settings are never created by a project-scoped install.
  assert!(!dir.path().join("agent").join("settings.json").exists());

  let configured = manager.list_configured_packages();
  assert_eq!(configured.len(), 1);
  assert_eq!(configured[0].scope, UserOrProject::Project);
}

#[test]
fn nested_install_uses_the_working_directory_but_persists_at_the_repository() {
  let dir = tempfile::tempdir().unwrap();
  let agent = dir.path().join("agent");
  let root = dir.path().join("repo");
  let cwd = root.join("nested");
  let package = cwd.join("pkg");
  std::fs::create_dir_all(&package).unwrap();
  std::fs::write(root.join(".git"), "gitdir: ../worktree").unwrap();
  let mut manager = PackageManager::new(&cwd, &agent, SettingsManager::create(&cwd, &agent));
  manager
    .install_and_persist("./pkg", UserOrProject::Project)
    .unwrap();
  let configured = manager.list_configured_packages();
  assert_eq!(configured[0].source, "../nested/pkg");
  assert_eq!(configured[0].installed_path.as_ref(), Some(&package));
  assert!(root.join(".eukhe/settings.json").is_file());
  assert!(!cwd.join(".eukhe").exists());
}

#[test]
fn equivalent_local_path_forms_remove_by_identity() {
  let (dir, mut manager) = setup();
  make_pkg(&dir, "remove-pkg");
  manager
    .install_and_persist("./remove-pkg", UserOrProject::User)
    .unwrap();
  // A trailing slash resolves to the same identity.
  assert!(manager
    .remove_and_persist("./remove-pkg/", UserOrProject::User)
    .unwrap());
}

#[test]
fn filtered_entries_list_and_remove_by_source() {
  let (dir, mut manager) = setup();
  std::fs::create_dir_all(dir.path().join("agent")).unwrap();
  std::fs::write(
    dir.path().join("agent").join("settings.json"),
    r#"{"packages": [{"source": "./filtered-pkg", "skills": ["skills/*.md"]}]}"#,
  )
  .unwrap();
  manager.settings.reload().unwrap();
  let configured = manager.list_configured_packages();
  assert_eq!(configured.len(), 1);
  assert!(configured[0].filtered);
  assert_eq!(configured[0].source, "./filtered-pkg");

  assert!(!manager
    .remove_source_from_settings("./filtered-pkg", UserOrProject::User)
    .unwrap());
  let agent_local = dir.path().join("agent").join("filtered-pkg");
  assert!(manager
    .remove_source_from_settings(&agent_local.display().to_string(), UserOrProject::User)
    .unwrap());
  assert_eq!(manager.list_configured_packages().len(), 0);
}

#[test]
fn progress_events_report_start_and_error() {
  let (_dir, mut manager) = setup();
  let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
  let sink = std::sync::Arc::clone(&events);
  manager.set_progress_callback(Box::new(move |event| {
    sink.lock().unwrap().push((
      event.kind,
      event.action,
      event.source.clone(),
      event.message.clone(),
    ));
  }));
  let error = manager
    .install_and_persist("./no-such-pkg", UserOrProject::User)
    .unwrap_err();
  assert_ne!(error.to_string().len(), 0);
  let events = events.lock().unwrap();
  assert_eq!(events[0].0, ProgressEventKind::Start);
  assert_eq!(events[0].1, ProgressAction::Install);
  assert_eq!(events[0].3.as_deref(), Some("Installing ./no-such-pkg..."));
  assert_eq!(events[1].0, ProgressEventKind::Error);
}
