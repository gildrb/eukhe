use super::*;
use crate::resources::settings::types::{MarkdownSettings, StreamPaceSettings, TerminalSettings};

#[test]
fn in_memory_loads_merges_and_saves() {
  let mut manager = SettingsManager::in_memory(&Settings::default());
  manager
    .set_default_model_and_provider("local-inference", "z-ai/glm-5.3")
    .unwrap()
    .applied()
    .expect("the value applies");
  let chat = |manager: &SettingsManager| {
    crate::providers::models::roles::role_model(
      manager.cvars(),
      eukhe_types::model_roles::ModelRole::Chat,
    )
    .selector
  };
  assert_eq!(
    chat(&manager).as_deref(),
    Some("local-inference/z-ai/glm-5.3")
  );
  assert_eq!(
    manager.get_recent_models(),
    vec!["local-inference/z-ai/glm-5.3".to_string()]
  );
  manager.reload().unwrap();
  assert_eq!(
    chat(&manager).as_deref(),
    Some("local-inference/z-ai/glm-5.3")
  );
}

#[test]
fn project_overlay_tracks_first_write_global_changes_and_removal() {
  let dir = tempfile::tempdir().expect("settings directory");
  let cwd = dir.path().join("cwd");
  let agent = dir.path().join("agent");
  std::fs::create_dir_all(cwd.join(".eukhe")).expect("project");
  std::fs::create_dir_all(&agent).expect("agent");
  let mut manager = SettingsManager::create(&cwd, &agent);
  manager
    .set_document(SettingsScope::Project, &table::THEME, &Value::from("local"))
    .expect("project write");
  manager
    .set_document(SettingsScope::Global, &table::THEME, &Value::from("global"))
    .expect("global write");
  manager
    .set_factory_enabled(true)
    .expect("factory write")
    .applied()
    .expect("applies");
  assert_eq!(manager.settings().theme.as_deref(), Some("local"));
  assert_eq!(manager.project_document().theme.as_deref(), Some("local"));
  assert_eq!(
    manager.config_scope(&table::THEME),
    Some(SettingsScope::Project)
  );
  assert_eq!(
    manager.settings().factory.as_ref().and_then(|f| f.enabled),
    Some(true)
  );
  std::fs::remove_file(cwd.join(".eukhe/settings.json")).expect("remove project settings");
  manager.reload().expect("reload");
  assert_eq!(manager.settings().theme.as_deref(), Some("global"));
  assert_eq!(manager.project_settings().theme, None);
  assert_eq!(manager.project_document().theme, None);
  assert_eq!(
    manager.config_scope(&table::THEME),
    Some(SettingsScope::Global)
  );
}

/// `factory.enabled` reads the GLOBAL scope only (the agent-dir
/// document the kernel's factory gate and `set_factory_enabled` use):
/// a project-scope override can never flip the gate out from under the
/// kernel — a project `.eukhe/settings.json` with `enabled: true`
/// leaves the factory disabled while the global setting says nothing
/// (Macroscope review finding: the merged read could diverge the
/// daemon's lane advertisement and the client's `/factory status`
/// from what the kernel would do).
#[test]
fn factory_enabled_reads_the_global_scope_only() {
  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path().join("cwd");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(cwd.join(".eukhe")).unwrap();
  std::fs::create_dir_all(&agent_dir).unwrap();
  std::fs::write(
    cwd.join(".eukhe/settings.json"),
    r#"{ "factory": { "enabled": true } }"#,
  )
  .unwrap();

  let mut manager = SettingsManager::create(&cwd, &agent_dir);
  assert!(
    !manager.get_factory_enabled(),
    "a project-scope override never enables the gate"
  );

  manager
    .set_factory_enabled(true)
    .expect("set factory enabled")
    .applied()
    .expect("the value applies");
  assert!(manager.get_factory_enabled());
  let content = std::fs::read_to_string(agent_dir.join("settings.json")).expect("global file");
  assert!(
    content.contains(r#""enabled": true"#),
    "the write lands in the global document the kernel gate reads: {content}"
  );

  manager
    .set_factory_enabled(false)
    .expect("set factory disabled")
    .applied()
    .expect("the value applies");
  assert!(!manager.get_factory_enabled());
}

/// `terminal.fullscreen` survives eukhe saving another setting, and its
/// own setter saves it (in the global config.cfg, over settings.json).
#[test]
fn fullscreen_survives_an_unrelated_save_and_persists() {
  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path().join("cwd");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&cwd).unwrap();
  std::fs::create_dir_all(&agent_dir).unwrap();
  let path = agent_dir.join("settings.json");
  let document = r#"{ "terminal": { "fullscreen": true } }"#;
  std::fs::write(&path, document).unwrap();

  let mut manager = SettingsManager::create(&cwd, &agent_dir);
  assert!(manager.get_fullscreen());
  manager
    .set_theme("dark".to_string())
    .expect("set theme")
    .applied()
    .expect("the value applies");
  assert!(SettingsManager::create(&cwd, &agent_dir).get_fullscreen());

  manager
    .set_fullscreen(false)
    .expect("set fullscreen")
    .applied()
    .expect("the value applies");
  assert!(!SettingsManager::create(&cwd, &agent_dir).get_fullscreen());
  assert_eq!(
    (
      std::fs::read_to_string(&path).unwrap(),
      std::fs::read_to_string(agent_dir.join("config.cfg")).unwrap()
    ),
    (
      document.to_owned(),
      "set theme dark\nset terminal.fullscreen false\n".to_owned()
    )
  );
}

/// Regression (audit H2): a setter wrote the typed copy loaded at
/// startup, so a field that failed to load (`compaction`, one bad
/// leaf) and a key another writer added since were deleted from
/// disk. A setter now saves only its own line of config.cfg: the
/// document stays as the other writer left it.
#[test]
fn a_setter_keeps_a_field_that_failed_to_load_and_a_concurrent_edit() {
  let dir = tempfile::tempdir().unwrap();
  let cwd = dir.path().join("cwd");
  let agent_dir = dir.path().join("agent");
  std::fs::create_dir_all(&cwd).unwrap();
  std::fs::create_dir_all(&agent_dir).unwrap();
  let path = agent_dir.join("settings.json");
  std::fs::write(
    &path,
    r#"{"compaction":{"enabled":false,"reserveTokens":"16k"},"theme":"x"}"#,
  )
  .unwrap();
  let mut manager = SettingsManager::create(&cwd, &agent_dir);
  // Another writer adds a key after the load.
  let edited =
    r#"{"compaction":{"enabled":false,"reserveTokens":"16k"},"theme":"x","defaultModel":"m"}"#;
  std::fs::write(&path, edited).unwrap();
  assert_eq!(
    manager.set_theme("y".to_string()).unwrap(),
    Persisted::Applies
  );
  assert_eq!(
    (
      std::fs::read_to_string(&path).unwrap(),
      SettingsManager::create(&cwd, &agent_dir).get_theme()
    ),
    (edited.to_owned(), Some("y".to_owned()))
  );
}

#[test]
fn code_block_indent_reads_markdown_settings_with_ts_default() {
  // `markdown.codeBlockIndent` (TS getCodeBlockIndent): absent -> the
  // TS default two spaces; set -> the configured string.
  let manager = SettingsManager::in_memory(&Settings::default());
  assert_eq!(manager.get_code_block_indent(), "  ");

  let settings = Settings {
    markdown: Some(MarkdownSettings {
      code_block_indent: Some("    ".to_string()),
      mermaid: None,
    }),
    ..Settings::default()
  };
  let manager = SettingsManager::in_memory(&settings);
  assert_eq!(manager.get_code_block_indent(), "    ");
}

/// `terminal.streamPace`: absent -> defaults (2, 3); set -> the values;
/// a `minChars` of 0 reads as 1.
#[test]
fn stream_pace_reads_terminal_settings_with_defaults() {
  let read = |pace: Option<StreamPaceSettings>| {
    let manager = SettingsManager::in_memory(&Settings {
      terminal: Some(TerminalSettings {
        stream_pace: pace,
        ..TerminalSettings::default()
      }),
      ..Settings::default()
    });
    (
      manager.get_stream_pace_min_chars(),
      manager.get_stream_pace_lag(),
    )
  };
  let absent = SettingsManager::in_memory(&Settings::default());
  assert_eq!(
    (
      absent.get_stream_pace_min_chars(),
      absent.get_stream_pace_lag()
    ),
    (2, 3)
  );
  assert_eq!(read(None), (2, 3));
  assert_eq!(
    read(Some(StreamPaceSettings {
      min_chars: Some(5),
      lag: Some(0),
    })),
    (5, 0)
  );
  assert_eq!(
    read(Some(StreamPaceSettings {
      min_chars: Some(0),
      lag: None,
    })),
    (1, 3)
  );
  assert_eq!(
    read(Some(StreamPaceSettings {
      min_chars: Some(u64::MAX),
      lag: Some(u64::MAX),
    })),
    (usize::MAX, usize::MAX)
  );
}

/// `budget.limits` is off until the principal turns it on, and a later
/// run reads it back; the plan reserve defaults to 20 percent.
#[test]
fn budget_limits_are_off_until_turned_on_and_read_back() {
  let dir = tempfile::tempdir().expect("tempdir");
  let (cwd, agent_dir) = (dir.path().join("cwd"), dir.path().join("agent"));
  std::fs::create_dir_all(&cwd).expect("cwd");
  let mut manager = SettingsManager::create(&cwd, &agent_dir);
  let before = (
    manager.get_budget_limits(),
    manager.get_budget_plan_reserve(),
    manager.get_budget_profile(),
  );
  let persisted = manager
    .set_budget_limits(BudgetLimitsMode::On)
    .expect("saved");
  let after = SettingsManager::create(&cwd, &agent_dir).get_budget_limits();
  assert_eq!(
    (before, persisted, after),
    (
      (BudgetLimitsMode::Off, 20, Value::Null),
      Persisted::Applies,
      BudgetLimitsMode::On
    )
  );
}

/// TS #2709: the Ctrl+O level persists as the global `chatDetail`
/// setting — a later run reads it back — and anything but the three
/// TS levels reads as the `overview` startup default (the collapse
/// mode; operator directive 2026-09-28).
#[test]
fn chat_detail_persists_the_chosen_level_with_the_startup_fallback() {
  let mut manager = SettingsManager::in_memory(&Settings::default());
  assert_eq!(manager.get_chat_detail(), "overview");
  manager
    .set_chat_detail("all")
    .unwrap()
    .applied()
    .expect("the value applies");
  assert_eq!(manager.get_chat_detail(), "all");
  manager.reload().unwrap();
  assert_eq!(
    manager.get_chat_detail(),
    "all",
    "the saved level survives a reload (a later chat re-reads it)"
  );
  manager
    .set_chat_detail("details")
    .unwrap()
    .applied()
    .expect("the value applies");
  assert_eq!(
    manager.get_chat_detail(),
    "details",
    "a saved details level reads back exactly (the Ctrl+O thinking reveal persists)"
  );
  assert_eq!(
    manager
      .set_chat_detail("verbose")
      .map_err(|error| error.to_string()),
    Err("`verbose` is not a value of `chatDetail` (one of overview, details, all)".to_string()),
    "an invalid value is refused and never written"
  );
  assert_eq!(manager.get_chat_detail(), "details");
}

/// The `/scoped-models` save persists `enabledModels` (pinned levels
/// included) across a reload; an empty list clears the scope.
#[test]
fn enabled_models_persist_and_clear() {
  let mut manager = SettingsManager::in_memory(&Settings::default());
  let patterns = vec![
    "anthropic/claude-haiku-5-5:low".to_string(),
    "openai-codex/gpt-6-sol".to_string(),
  ];
  manager
    .set_enabled_models(&patterns)
    .unwrap()
    .applied()
    .expect("the value applies");
  manager.reload().unwrap();
  assert_eq!(manager.get_enabled_models(), Some(patterns));
  manager
    .set_enabled_models(&[])
    .unwrap()
    .applied()
    .expect("the value applies");
  assert_eq!(manager.get_enabled_models(), None);
}

/// The steering default is "all" (every queued steer co-delivers as
/// ONE turn at the next tool-call boundary) with "one-at-a-time"
/// selectable; the follow-up default stays "one-at-a-time".
#[test]
fn steering_mode_defaults_to_all_follow_ups_stay_one_at_a_time() {
  let mut manager = SettingsManager::in_memory(&Settings::default());
  assert_eq!(manager.get_steering_mode(), QueueModeSetting::All);
  assert_eq!(manager.get_follow_up_mode(), QueueModeSetting::OneAtATime);
  manager
    .set_steering_mode(QueueModeSetting::OneAtATime)
    .unwrap()
    .applied()
    .expect("the value applies");
  assert_eq!(
    manager.get_steering_mode(),
    QueueModeSetting::OneAtATime,
    "the explicit one-at-a-time setting still selects one-per-turn"
  );
}

#[test]
fn migrations_apply_on_load() {
  let storage: Arc<dyn SettingsStorage> =
    Arc::new(super::super::storage::InMemorySettingsStorage::default());
  storage
    .with_lock(SettingsScope::Global, &mut |_| {
      Some(r#"{ "queueMode": "all" }"#.into())
    })
    .unwrap();
  let manager = SettingsManager::from_storage(storage);
  assert_eq!(manager.get_steering_mode(), QueueModeSetting::All);
}

#[test]
fn wrong_typed_fields_never_fail_load() {
  let storage: Arc<dyn SettingsStorage> =
    Arc::new(super::super::storage::InMemorySettingsStorage::default());
  storage
    .with_lock(SettingsScope::Global, &mut |_| {
      Some(r#"{ "defaultProvider": 42, "theme": "eukhe" }"#.into())
    })
    .unwrap();
  let manager = SettingsManager::from_storage(storage);
  assert_eq!(
    manager.cvars().optional_text(&table::DEFAULT_PROVIDER),
    None
  );
  assert_eq!(manager.get_theme().as_deref(), Some("eukhe"));
}

#[test]
fn idle_eviction_semantics() {
  let eviction = |minutes: Option<serde_json::Value>| {
    SettingsManager::in_memory(&Settings {
      idle_eviction_minutes: minutes,
      ..Settings::default()
    })
    .get_idle_eviction()
  };
  assert_eq!(eviction(None), IdleEviction::Minutes(15));
  assert_eq!(eviction(Some(serde_json::json!("off"))), IdleEviction::Off);
  assert_eq!(
    eviction(Some(serde_json::json!(0))),
    IdleEviction::Minutes(15)
  );
  assert_eq!(
    eviction(Some(serde_json::json!(45))),
    IdleEviction::Minutes(45)
  );
}

#[test]
fn compaction_toggle_defaults_on_and_persists() {
  let mut manager = SettingsManager::in_memory(&Settings::default());
  assert!(manager.get_compaction_enabled());
  manager
    .set_compaction_enabled(false)
    .unwrap()
    .applied()
    .expect("the value applies");
  assert!(!manager.get_compaction_enabled());
  manager.reload().unwrap();
  assert!(!manager.get_compaction_enabled());
}

#[test]
fn session_archive_policy_semantics() {
  let policy = |age: Option<serde_json::Value>, count: Option<serde_json::Value>| {
    SettingsManager::in_memory(&Settings {
      session_archive_max_age_days: age,
      session_archive_max_sessions: count,
      ..Settings::default()
    })
    .get_session_archive_policy()
  };
  // Absent keys: both rules on with their defaults.
  assert_eq!(
    policy(None, None),
    SessionArchivePolicy {
      max_age_days: Some(30),
      max_sessions: Some(200),
    }
  );
  // "off"/"none" disable a rule; malformed values fall back to the
  // default (the `idleEvictionMinutes` grammar); a count of 0 is off.
  assert_eq!(
    policy(
      Some(serde_json::json!("off")),
      Some(serde_json::json!("none"))
    ),
    SessionArchivePolicy {
      max_age_days: None,
      max_sessions: None,
    }
  );
  assert_eq!(
    policy(Some(serde_json::json!(0)), Some(serde_json::json!(0))),
    SessionArchivePolicy {
      max_age_days: Some(30),
      max_sessions: None,
    }
  );
  assert_eq!(
    policy(Some(serde_json::json!(14)), Some(serde_json::json!(50))),
    SessionArchivePolicy {
      max_age_days: Some(14),
      max_sessions: Some(50),
    }
  );
}

/// `memory.settleTimeoutMs`: unset and `0` take the default (as
/// `subagentStallMs` and `maxToolRounds` read `0`); `0` once meant
/// no wait at all, so every turn showed unbuilt lines cut short.
#[test]
fn memory_settle_timeout_zero_takes_the_default() {
  let settle = |ms| {
    SettingsManager::in_memory(&Settings {
      memory: Some(crate::resources::settings::types::MemorySettings {
        settle_timeout_ms: ms,
        ..Default::default()
      }),
      ..Settings::default()
    })
    .get_memory_settle_timeout()
  };
  assert_eq!(settle(None), crate::session::memory::SETTLE_TIMEOUT);
  assert_eq!(settle(Some(0)), crate::session::memory::SETTLE_TIMEOUT);
  assert_eq!(settle(Some(1_500)), std::time::Duration::from_millis(1_500));
}

#[test]
fn reload_refreshes_load_errors_and_preserves_pending_profile_errors() {
  let store = Arc::new(super::super::storage::InMemorySettingsStorage::default());
  store
    .with_lock(SettingsScope::Global, &mut |_| Some("{".into()))
    .unwrap();
  let mut manager = SettingsManager::from_storage(store.clone());
  let profile = SettingsError {
    scope: SettingsScope::Global,
    message: "profile error".into(),
  };
  manager.push_errors([profile.clone()]);
  let initial = manager.errors().to_vec();
  manager.reload().unwrap();
  manager.reload().unwrap();
  assert_eq!(manager.errors(), initial);
  store
    .with_lock(SettingsScope::Global, &mut |_| Some("{}".into()))
    .unwrap();
  manager.reload().unwrap();
  assert_eq!(manager.drain_errors(), [profile]);
  manager.reload().unwrap();
  assert_eq!(manager.errors(), []);
}
