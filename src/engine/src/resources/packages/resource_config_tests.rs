use super::*;

fn metadata(
  source: MetadataSource,
  scope: SourceScope,
  origin: ResourceOrigin,
  base_dir: Option<PathBuf>,
) -> PathMetadata {
  PathMetadata {
    source,
    scope,
    origin,
    base_dir,
  }
}

fn settings_fixture() -> (tempfile::TempDir, SettingsManager) {
  let root = tempfile::tempdir().unwrap();
  let agent_dir = root.path().join("agent");
  std::fs::create_dir_all(&agent_dir).unwrap();
  let cwd = root.path().join("work");
  std::fs::create_dir_all(&cwd).unwrap();
  let settings = SettingsManager::create(&cwd, &agent_dir);
  (root, settings)
}

fn user_skill_item(root: &Path) -> ResourceItem {
  ResourceItem {
    path: root
      .join("agent")
      .join("skills")
      .join("my-skill")
      .join("SKILL.md"),
    enabled: true,
    metadata: metadata(
      MetadataSource::Auto,
      SourceScope::User,
      ResourceOrigin::TopLevel,
      None,
    ),
    resource_type: ResourceType::Skills,
    display_name: "my-skill".to_string(),
    group_key: String::new(),
    subgroup_key: String::new(),
  }
}

#[test]
fn toggling_a_user_skill_writes_the_disable_then_enable_pattern() {
  let (root, mut settings) = settings_fixture();
  let cwd = root.path().join("work");
  let agent_dir = root.path().join("agent");
  let item = user_skill_item(root.path());
  let written = toggle_resource(&mut settings, &cwd, &agent_dir, &item, false).unwrap();
  assert_eq!(written, "-skills/my-skill/SKILL.md");
  assert_eq!(
    settings.global_settings().skills,
    Some(vec!["-skills/my-skill/SKILL.md".to_string()])
  );
  // Toggling back replaces the disable pattern with the enable one.
  let written = toggle_resource(&mut settings, &cwd, &agent_dir, &item, true).unwrap();
  assert_eq!(written, "+skills/my-skill/SKILL.md");
  assert_eq!(
    settings.global_settings().skills,
    Some(vec!["+skills/my-skill/SKILL.md".to_string()])
  );
}

#[test]
fn toggling_a_bundled_skill_keys_off_the_bundled_dir() {
  let (root, mut settings) = settings_fixture();
  let cwd = root.path().join("work");
  let agent_dir = root.path().join("agent");
  let mut item = user_skill_item(root.path());
  item.metadata.source = MetadataSource::Builtin;
  item.metadata.base_dir = Some(PathBuf::from("/exe/skills"));
  item.path = PathBuf::from("/exe/skills/bundled-skill/SKILL.md");
  let written = toggle_resource(&mut settings, &cwd, &agent_dir, &item, false).unwrap();
  assert_eq!(written, "-bundled-skill/SKILL.md");
}

#[test]
fn toggling_a_project_resource_writes_the_project_scope() {
  let (root, mut settings) = settings_fixture();
  let cwd = root.path().join("work");
  let agent_dir = root.path().join("agent");
  let mut item = user_skill_item(root.path());
  item.metadata.scope = SourceScope::Project;
  item.path = cwd
    .join(crate::resources::settings::CONFIG_DIR_NAME)
    .join("skills")
    .join("p-skill")
    .join("SKILL.md");
  let nested = cwd.join("src/nested");
  std::fs::create_dir_all(&nested).unwrap();
  let written = toggle_resource(&mut settings, &nested, &agent_dir, &item, true).unwrap();
  assert_eq!(written, "+skills/p-skill/SKILL.md");
  assert_eq!(
    settings.project_document().skills,
    Some(vec!["+skills/p-skill/SKILL.md".to_string()])
  );
}

#[test]
fn toggling_a_package_resource_writes_a_filter_entry() {
  let (root, mut settings) = settings_fixture();
  let cwd = root.path().join("work");
  let agent_dir = root.path().join("agent");
  settings
    .set_scope_packages(
      crate::resources::settings::SettingsScope::Global,
      vec![serde_json::json!("npm:foo/bar")],
    )
    .unwrap();
  let item = ResourceItem {
    path: PathBuf::from("/installed/pkg/skills/pack-skill/SKILL.md"),
    enabled: true,
    metadata: metadata(
      MetadataSource::Package("npm:foo/bar".to_string()),
      SourceScope::User,
      ResourceOrigin::Package,
      Some(PathBuf::from("/installed/pkg")),
    ),
    resource_type: ResourceType::Skills,
    display_name: "pack-skill".to_string(),
    group_key: String::new(),
    subgroup_key: String::new(),
  };
  let written = toggle_resource(&mut settings, &cwd, &agent_dir, &item, false).unwrap();
  assert_eq!(written, "-skills/pack-skill/SKILL.md");
  assert_eq!(
    settings.global_settings().packages,
    Some(vec![serde_json::json!({
        "source": "npm:foo/bar",
        "skills": ["-skills/pack-skill/SKILL.md"],
    })])
  );
}

#[test]
fn relative_paths_match_ts_semantics() {
  assert_eq!(
    relative_path(Path::new("/a/b"), Path::new("/a/b/c/d.md")),
    "c/d.md"
  );
  assert_eq!(
    relative_path(Path::new("/a/b"), Path::new("/a/x/d.md")),
    "../x/d.md"
  );
  assert_eq!(relative_path(Path::new("/a"), Path::new("/a")), ".");
}
