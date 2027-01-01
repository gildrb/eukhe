use super::*;

/// `terminal.streamPace` in the settings file reaches the TUI rate; a
/// `minChars` of 0 reads as 1.
#[test]
fn stream_pace_reads_the_terminal_settings() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  std::fs::write(
    agent_dir.join("settings.json"),
    r#"{ "terminal": { "streamPace": { "minChars": 0, "lag": 7 } } }"#,
  )
  .expect("settings file");
  let settings = CliClientSettings::new(
    dir.path().to_path_buf(),
    agent_dir,
    CliThemeFlags::default(),
  );
  assert_eq!(
    settings.stream_pace(),
    eukhe_tui::pace::PaceRate { min: 1, lag: 7 }
  );
}

/// The seam over the real settings store: every write persists through
/// the eukhe-core manager and the setter refreshes the cached manager
/// so the next read sees it.
#[test]
fn seam_round_trips_through_the_settings_store() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  let settings = CliClientSettings::new(
    dir.path().to_path_buf(),
    agent_dir.clone(),
    CliThemeFlags::default(),
  );

  // The TS defaults read first.
  assert!(settings.show_images());
  assert!(!settings.quiet_startup());
  assert_eq!(settings.idle_eviction_minutes(), "15");
  assert_eq!(settings.mermaid_rendering_mode(), "streaming");
  assert_eq!(settings.tree_filter_mode(), "user-only");
  assert!(settings.warnings_anthropic_extra_usage());
  assert_eq!(settings.stream_pace(), eukhe_tui::pace::PaceRate::DEFAULT);
  assert_eq!(settings.chat_detail(), "overview");
  assert!(settings.fullscreen());

  // Writes persist (the settings file lands in the agent dir).
  settings.set_theme("dark").expect("theme");
  settings.set_idle_eviction_minutes("off").expect("idle");
  settings.set_tree_filter_mode("all").expect("tree filter");
  settings.set_show_images(false).expect("show images");
  assert!(settings.fullscreen());
  settings.set_fullscreen(false).expect("fullscreen");

  assert_eq!(settings.theme().as_deref(), Some("dark"));
  assert_eq!(settings.idle_eviction_minutes(), "off");
  assert_eq!(settings.tree_filter_mode(), "all");
  assert!(!settings.show_images());
  assert!(!settings.fullscreen());

  // The persisted file the real consumers read: the global config.cfg.
  assert_eq!(
    std::fs::read_to_string(agent_dir.join("config.cfg")).expect("config.cfg"),
    "set theme dark\nset idleEvictionMinutes off\nset treeFilterMode all\n\
             set terminal.showImages false\nset terminal.fullscreen false\n"
  );

  assert!(!settings.factory_enabled());
  settings.set_factory_enabled(true).expect("factory enabled");
  assert!(settings.factory_enabled());
  let content = std::fs::read_to_string(agent_dir.join("settings.json")).expect("settings file");
  let value: serde_json::Value = serde_json::from_str(&content).expect("parse");
  assert_eq!(value["factory"]["enabled"], true);
  settings
    .set_factory_enabled(false)
    .expect("factory disabled");
  assert!(!settings.factory_enabled());
  let content = std::fs::read_to_string(agent_dir.join("settings.json")).expect("settings file");
  let value: serde_json::Value = serde_json::from_str(&content).expect("parse");
  assert_eq!(value["factory"]["enabled"], false);
}

#[test]
fn getters_serve_the_cached_manager_and_setters_refresh_it() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  let settings = CliClientSettings::new(
    dir.path().to_path_buf(),
    agent_dir.clone(),
    CliThemeFlags::default(),
  );
  assert!(settings.show_images());
  std::fs::write(
    agent_dir.join("settings.json"),
    r#"{ "terminal": { "showImages": false } }"#,
  )
  .expect("settings file");
  assert!(
    settings.show_images(),
    "getters reuse the loaded manager until a setter refreshes it"
  );
  settings.set_theme("dark").expect("theme");
  assert!(
    !settings.show_images(),
    "a setter refreshes the manager from the settings files"
  );
}

/// Every non-chat role's global key, in `ModelRole::ALL` order.
const ROLE_KEYS: [(ModelRole, &str); 12] = [
  (ModelRole::Memory, "memory.model"),
  (ModelRole::Auxiliary, "auxiliaryModel"),
  (ModelRole::Image, "imageModel"),
  (ModelRole::Subagent, "subagentDefaultModel"),
  (ModelRole::Worker, "workerModel"),
  (ModelRole::Gateway, "gateway.signal.model"),
  (ModelRole::Query, "rlm.queryModel"),
  (ModelRole::Titles, "modelRoles.tiny"),
  (ModelRole::Judge, "modelRoles.judge"),
  (ModelRole::Translate, "modelRoles.translate"),
  (ModelRole::Speech, "modelRoles.speech"),
  (ModelRole::Dictation, "modelRoles.dictation"),
];

fn role_settings(dir: &std::path::Path) -> Arc<CliClientSettings> {
  let agent_dir = dir.join("agent");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  CliClientSettings::new(dir.to_path_buf(), agent_dir, CliThemeFlags::default())
}

/// The hub's role list reads each role's own key from the global
/// settings.json; `chat` reads the default provider and model.
#[test]
fn each_model_role_reads_its_key() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  std::fs::create_dir_all(dir.path().join("agent")).expect("agent dir");
  let mut document = serde_json::json!({
      "defaultProvider": "p",
      "defaultModel": "chat-model",
  });
  for (role, key) in ROLE_KEYS {
    let path: Vec<&str> = key.split('.').collect();
    let mut node = &mut document;
    for part in &path[..path.len() - 1] {
      node = node
        .as_object_mut()
        .expect("object")
        .entry(*part)
        .or_insert_with(|| serde_json::json!({}));
    }
    node[path[path.len() - 1]] = serde_json::json!(format!("p/{}", role.id()));
  }
  std::fs::write(
    dir.path().join("agent").join("settings.json"),
    document.to_string(),
  )
  .expect("settings.json");
  let settings = role_settings(dir.path());
  let read = |role| settings.model_role(role, "").expect("store");
  assert_eq!(
    (read(ModelRole::Chat).selector, read(ModelRole::Chat).source),
    (Some("p/chat-model".to_owned()), ModelRoleSource::Global)
  );
  for (role, _) in ROLE_KEYS {
    let value = read(role);
    assert_eq!(
      (value.selector, value.source),
      (Some(format!("p/{}", role.id())), ModelRoleSource::Global),
      "{}",
      role.id()
    );
  }
}

/// Assigning a role writes its key to the global config.cfg (the
/// `/set --global` path) and the next read sees it; `memory` keeps
/// its thinking in the same write; `chat` and a stray thinking level
/// are refused.
#[test]
fn assigning_a_model_role_writes_its_global_key() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let settings = role_settings(dir.path());
  for (role, key) in ROLE_KEYS {
    let selector = format!("prov/{}-model", role.id());
    settings
      .set_model_role(role, &selector, None)
      .expect("assign");
    let cfg =
      std::fs::read_to_string(dir.path().join("agent").join("config.cfg")).expect("config.cfg");
    assert!(
      cfg
        .lines()
        .any(|line| line.starts_with(&format!("set {key} ")) && line.contains(&selector)),
      "{key} in {cfg}"
    );
    let value = settings.model_role(role, "").expect("store");
    assert_eq!(
      (value.selector, value.source),
      (Some(selector), ModelRoleSource::Global)
    );
  }
  settings
    .set_model_role(
      ModelRole::Memory,
      "prov/m",
      Some(eukhe_types::ai::ModelThinkingLevel::High),
    )
    .expect("memory with thinking");
  assert_eq!(
    settings
      .model_role(ModelRole::Memory, "")
      .expect("store")
      .thinking,
    Some(eukhe_types::ai::ModelThinkingLevel::High)
  );
  assert!(settings
    .set_model_role(ModelRole::Chat, "p/m", None)
    .is_err());
  assert!(settings
    .set_model_role(
      ModelRole::Image,
      "p/m",
      Some(eukhe_types::ai::ModelThinkingLevel::Low)
    )
    .is_err());
}

/// Clearing a role unsets it in both global files: it reads unset and
/// falls back (a text tiny role to the session model its chain picks;
/// with no installed local model and no session model, none).
#[test]
fn clearing_a_model_role_falls_back() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let settings = role_settings(dir.path());
  std::fs::write(
    dir.path().join("agent").join("settings.json"),
    r#"{ "modelRoles": { "tiny": "local/lfm2.5-350m" } }"#,
  )
  .expect("settings.json");
  settings
    .set_model_role(ModelRole::Titles, "local/lfm2.5-230m", None)
    .expect("assign");
  settings.clear_model_role(ModelRole::Titles).expect("clear");
  let value = settings
    .model_role(ModelRole::Titles, "prov/session")
    .expect("store");
  assert_eq!(
    (value.selector, value.source, value.fallback),
    (None, ModelRoleSource::Unset, "prov/session".to_owned())
  );
  assert_eq!(
    settings
      .model_role(ModelRole::Titles, "")
      .expect("store")
      .fallback,
    "no model available"
  );
  assert_eq!(
    settings
      .model_role(ModelRole::Speech, "prov/session")
      .expect("store")
      .fallback,
    "no model available",
    "speech takes no remote model"
  );
  assert!(settings.clear_model_role(ModelRole::Chat).is_err());
}

/// With the all-roles model set, the hub reads every role's source:
/// its own model where it has one, the all-roles model for the others
/// that take it, the default for speech and dictation; clearing the
/// all-roles model returns them to their defaults.
#[test]
fn roles_without_their_own_model_read_the_all_roles_model() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  std::fs::create_dir_all(dir.path().join("agent")).expect("agent dir");
  std::fs::write(
    dir.path().join("agent").join("config.cfg"),
    "set modelRoles.all p/all\nset memory.model p/own\n",
  )
  .expect("config.cfg");
  let settings = role_settings(dir.path());
  let sources: Vec<(ModelRole, Option<String>, ModelRoleSource)> = ModelRole::ALL
    .into_iter()
    .map(|role| {
      let value = settings.model_role(role, "p/session").expect("store");
      (role, value.selector, value.source)
    })
    .collect();
  let all = |role| (role, Some("p/all".to_owned()), ModelRoleSource::AllRoles);
  assert_eq!(
    sources,
    [
      all(ModelRole::Chat),
      (
        ModelRole::Memory,
        Some("p/own".to_owned()),
        ModelRoleSource::Global
      ),
      all(ModelRole::Auxiliary),
      all(ModelRole::Image),
      all(ModelRole::Subagent),
      all(ModelRole::Worker),
      all(ModelRole::Gateway),
      all(ModelRole::Query),
      all(ModelRole::Titles),
      all(ModelRole::Judge),
      all(ModelRole::Translate),
      (ModelRole::Speech, None, ModelRoleSource::Unset),
      (ModelRole::Dictation, None, ModelRoleSource::Unset),
    ]
  );
  assert_eq!(
    settings.all_roles_model(),
    Some(ModelRoleValue {
      selector: Some("p/all".to_owned()),
      source: ModelRoleSource::Global,
      fallback: "each role's default".to_owned(),
      thinking: None,
    })
  );
  assert_eq!(settings.image_model().as_deref(), Some("p/all"));
  settings.clear_all_roles_model().expect("clear");
  assert_eq!(
    (
      settings.all_roles_model().map(|value| value.selector),
      settings
        .model_role(ModelRole::Auxiliary, "p/session")
        .map(|value| (value.selector, value.source)),
    ),
    (Some(None), Some((None, ModelRoleSource::Unset)))
  );
}

/// Regression (audit M2, then v0.10.61): a theme pick while the global
/// config.cfg sets the theme was saved to settings.json, where the cfg
/// line shadowed it. The pick replaces the cfg line and applies; only a
/// project's config.cfg sets over it, and the setter says so.
#[test]
fn a_setting_picked_in_the_ui_sticks_and_a_project_override_says_so() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let project_cfg = dir.path().join("project").join(".eukhe").join("config.cfg");
  std::fs::create_dir_all(&agent_dir).expect("agent dir");
  std::fs::create_dir_all(project_cfg.parent().expect("project dir")).expect("project");
  std::fs::write(agent_dir.join("config.cfg"), "set theme light\n").expect("config.cfg");
  std::fs::write(&project_cfg, "set theme mono\n").expect("project config.cfg");
  let settings = CliClientSettings::new(
    dir.path().to_path_buf(),
    agent_dir.clone(),
    CliThemeFlags::default(),
  );
  let in_project = CliClientSettings::new(
    dir.path().join("project"),
    agent_dir.clone(),
    CliThemeFlags::default(),
  );
  settings.set_theme("dark").expect("applies");
  let error = in_project
    .set_theme("dusk")
    .expect_err("the project sets it");
  let persisted = CliClientSettings::new(
    dir.path().to_path_buf(),
    agent_dir.clone(),
    CliThemeFlags::default(),
  );
  assert_eq!(
    (
      settings.theme(),
      persisted.theme(),
      std::fs::read_to_string(agent_dir.join("config.cfg")).expect("config.cfg"),
      error.to_string(),
      in_project.theme(),
    ),
    (
      Some("dark".to_owned()),
      Some("dusk".to_owned()),
      "set theme dusk\n".to_owned(),
      format!(
        "`theme` is saved, but {} sets it for this project, so that value applies here",
        project_cfg.display()
      ),
      Some("mono".to_owned()),
    )
  );
}

/// The registered themes are the resource system's (here an
/// auto-discovered agent-dir theme) plus the `--theme` paths;
/// `--no-themes` keeps only the `--theme` paths.
#[test]
fn theme_sources_register_the_resource_themes_and_the_cli_paths() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let auto = agent_dir.join("themes").join("auto.json");
  let cli_theme = dir.path().join("cli.json");
  std::fs::create_dir_all(auto.parent().expect("themes dir")).expect("themes dir");
  std::fs::write(&auto, "{}").expect("auto theme");
  std::fs::write(&cli_theme, "{}").expect("cli theme");
  let flags = CliThemeFlags {
    paths: vec![cli_theme.clone()],
    no_themes: false,
  };
  let settings = CliClientSettings::new(dir.path().to_path_buf(), agent_dir.clone(), flags.clone());
  assert_eq!(
    settings.theme_sources(),
    ThemeSources {
      registered: vec![auto, cli_theme.clone()],
      custom_dir: Some(agent_dir.join("themes")),
      diagnostics: Vec::new(),
    }
  );
  let settings = CliClientSettings::new(
    dir.path().to_path_buf(),
    agent_dir.clone(),
    CliThemeFlags {
      no_themes: true,
      ..flags
    },
  );
  assert_eq!(
    settings.theme_sources(),
    ThemeSources {
      registered: vec![cli_theme],
      custom_dir: Some(agent_dir.join("themes")),
      diagnostics: Vec::new(),
    }
  );
}

/// A theme warning lands in the agent log under the theme component.
#[test]
fn theme_warnings_go_to_the_agent_log() {
  let dir = tempfile::TempDir::new().expect("temp dir");
  let agent_dir = dir.path().join("agent");
  let settings = CliClientSettings::new(
    dir.path().to_path_buf(),
    agent_dir.clone(),
    CliThemeFlags::default(),
  );
  settings.log_theme_warning("Theme \"x\" unavailable");
  let raw = std::fs::read_to_string(agent_dir.join("logs").join("agent.jsonl")).expect("agent log");
  let entry: serde_json::Value = serde_json::from_str(raw.trim()).expect("one entry");
  assert_eq!(
    (&entry["level"], &entry["component"], &entry["msg"]),
    (
      &serde_json::json!("warn"),
      &serde_json::json!("coding-agent.theme"),
      &serde_json::json!("Theme \"x\" unavailable"),
    )
  );
}

#[test]
fn theme_discovery_is_cached_across_clones_until_the_next_write() {
  let root = tempfile::tempdir().unwrap();
  let settings = role_settings(root.path());
  let peer = (*settings).clone();
  let first = settings.theme_sources();
  let themes = root.path().join("agent/themes");
  std::fs::create_dir_all(&themes).unwrap();
  let path = themes.join("new.json");
  std::fs::write(&path, "{}").unwrap();
  assert_eq!(peer.theme_sources(), first);
  peer.set_theme("dark").unwrap();
  assert_eq!(settings.theme_sources().registered, [path]);
}

#[test]
fn a_write_sees_changed_and_removed_project_documents() {
  let root = tempfile::tempdir().unwrap();
  let project = root.path().join(".eukhe");
  std::fs::create_dir_all(&project).unwrap();
  let document = project.join("settings.json");
  std::fs::write(&document, r#"{"terminal":{"showImages":true}}"#).unwrap();
  let settings = role_settings(root.path());
  assert!(settings.read(|manager| !manager.needs_reload_after_write()));
  std::fs::write(&document, r#"{"terminal":{"showImages":false}}"#).unwrap();
  settings.set_theme("dark").unwrap();
  assert!(!settings.show_images());
  std::fs::remove_file(document).unwrap();
  settings.set_theme("dark").unwrap();
  assert!(settings.show_images());
}
