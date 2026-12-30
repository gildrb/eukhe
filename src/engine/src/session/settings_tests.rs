use eukhe_durable::harness::agent::resolve_settings;
use eukhe_durable::harness::types::{
  CompactionPolicy, ConversationRetryPolicy, QueueMode, DEFAULT_MAX_REQUEST_MS,
};

use super::*;

fn write(path: &Path, text: &str) {
  std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
  std::fs::write(path, text).expect("write");
}

#[test]
fn defaults_follow_eukhe_settings_defaults() {
  let dir = tempfile::tempdir().expect("tempdir");
  let settings = EukheSettings::new(dir.path().join("cwd"), dir.path().join("agent"));
  let resolved = resolve_settings(Some(&settings.current()));
  assert_eq!(
    resolved.retry,
    ConversationRetryPolicy {
      enabled: true,
      max_retries: 3,
      base_delay_ms: 2000.0,
      max_agent_delay_ms: Some(60000.0),
    }
  );
  assert_eq!(resolved.steering_mode, QueueMode::All);
  assert_eq!(resolved.follow_up_mode, QueueMode::OneAtATime);
  assert_eq!(resolved.stream, ConversationStreamOptions::default());
  assert_eq!(resolved.compaction.token_count, ThresholdTokens::Local);
}

#[test]
fn settings_changes_are_reflected_on_the_next_read() {
  let dir = tempfile::tempdir().expect("tempdir");
  let agent = dir.path().join("agent");
  let cwd = dir.path().join("cwd");
  std::fs::create_dir_all(&cwd).expect("cwd");
  write(
    &agent.join("settings.json"),
    r#"{"retry":{"maxRetries":7,"baseDelayMs":500,"provider":{"timeoutMs":9000,"maxRetryDelayMs":1000,"streamIdleTimeoutMs":45000,"streamRepeatLimit":12}},"compaction":{"enabled":false,"reserveTokens":1000,"keepRecentTokens":2000,"providerTokenCount":true},"steeringMode":"one-at-a-time","followUpMode":"all","transport":"sse"}"#,
  );
  let settings = EukheSettings::new(&cwd, &agent);
  let resolved = resolve_settings(Some(&settings.current()));
  assert_eq!(
    resolved.retry,
    ConversationRetryPolicy {
      enabled: true,
      max_retries: 7,
      base_delay_ms: 500.0,
      max_agent_delay_ms: Some(1000.0),
    }
  );
  assert_eq!(
    resolved.compaction,
    CompactionPolicy {
      enabled: false,
      reserve_tokens: 1000.0,
      trigger_tokens: None,
      keep_recent_tokens: 2000.0,
      background: BackgroundMargin::WindowPercent(10.0),
      token_count: ThresholdTokens::Provider,
      max_request_ms: DEFAULT_MAX_REQUEST_MS,
    }
  );
  assert_eq!(resolved.steering_mode, QueueMode::OneAtATime);
  assert_eq!(resolved.follow_up_mode, QueueMode::All);
  assert_eq!(
    resolved.stream,
    ConversationStreamOptions {
      transport: Some(Transport::Sse),
      timeout_ms: Some(9000.0),
      stream_idle_timeout_ms: Some(45000.0),
      stream_repeat_limit: Some(12),
      ..ConversationStreamOptions::default()
    }
  );

  // A longer document is a different stamp even within the mtime
  // granularity.
  write(
    &agent.join("settings.json"),
    r#"{"retry":{"enabled":false},  "steeringMode":"all"}"#,
  );
  let resolved = resolve_settings(Some(&settings.current()));
  assert!(!resolved.retry.enabled);
  assert_eq!(resolved.steering_mode, QueueMode::All);

  // The project scope is read too.
  write(
    &cwd.join(".eukhe").join("settings.json"),
    r#"{"followUpMode":"all"}"#,
  );
  let resolved = resolve_settings(Some(&settings.current()));
  assert_eq!(resolved.follow_up_mode, QueueMode::All);
}

#[test]
fn nested_session_follows_project_changes_without_moving_its_working_directory() {
  let dir = tempfile::tempdir().expect("tempdir");
  let root = dir.path().join("repo");
  let cwd = root.join("src/nested");
  std::fs::create_dir_all(&cwd).expect("cwd");
  std::fs::create_dir(root.join(".jj")).expect("repository");
  let settings = EukheSettings::new(&cwd, dir.path().join("agent"));
  write(&root.join(".eukhe/settings.json"), r#"{"theme":"dark"}"#);
  assert_eq!(settings.manager().get_theme().as_deref(), Some("dark"));
  write(&root.join(".eukhe/config.cfg"), "set theme light\n");
  assert_eq!(settings.manager().get_theme().as_deref(), Some("light"));
  assert_eq!(settings.cwd(), cwd);
}

/// A chat-memory root takes every queued follow-up into its next run
/// (`OptChat` §6) whatever `followUpMode` says, also after a reload;
/// the steering mode stays the setting's.
#[test]
fn a_chat_memory_root_takes_every_follow_up_at_once() {
  let dir = tempfile::tempdir().expect("tempdir");
  let agent = dir.path().join("agent");
  let cwd = dir.path().join("cwd");
  let settings = EukheSettings::chat_memory_root(&cwd, &agent);
  let resolved = resolve_settings(Some(&settings.current()));
  assert_eq!(resolved.steering_mode, QueueMode::All);
  assert_eq!(resolved.follow_up_mode, QueueMode::All);

  write(
    &agent.join("settings.json"),
    r#"{"steeringMode":"one-at-a-time","followUpMode":"one-at-a-time"}"#,
  );
  let resolved = resolve_settings(Some(&settings.current()));
  assert_eq!(resolved.steering_mode, QueueMode::OneAtATime);
  assert_eq!(resolved.follow_up_mode, QueueMode::All);
  assert_eq!(
    settings.manager().get_follow_up_mode(),
    QueueModeSetting::OneAtATime,
    "the setting itself reads back unchanged"
  );
}

#[test]
fn unchanged_files_reuse_the_loaded_settings() {
  let dir = tempfile::tempdir().expect("tempdir");
  let settings = EukheSettings::new(dir.path().join("cwd"), dir.path().join("agent"));
  assert!(Arc::ptr_eq(&settings.current(), &settings.current()));
  assert!(Arc::ptr_eq(&settings.manager(), &settings.manager()));
}

/// Regression: a bad line of the agent's profile and an alias of its
/// state that does not parse were only logged (or dropped without a
/// word); they are now in the manager's errors with the config files'.
#[test]
fn profile_and_agent_alias_errors_reach_the_manager() {
  use crate::resources::settings::SettingsScope;
  use crate::session::cvar_agent::AliasEntry;

  let dir = tempfile::tempdir().expect("tempdir");
  let agent = dir.path().join("agent");
  write(&agent.join("agents/main.cfg"), "set nope on\n");
  let settings = EukheSettings::new(dir.path().join("cwd"), &agent);
  settings.set_agent_state(AgentState {
    sets: crate::resources::settings::cvar::Sets::default(),
    aliases: vec![AliasEntry {
      name: "broken".to_string(),
      body: "set \"open".to_string(),
    }],
  });
  assert_eq!(
    settings
      .manager()
      .errors()
      .iter()
      .map(|error| (error.scope, error.message.clone()))
      .collect::<Vec<_>>(),
    vec![
      (
        SettingsScope::Global,
        "agents/main.cfg: no cvar `nope`".to_string()
      ),
      (
        SettingsScope::Global,
        "agent state: alias `broken` does not parse: line 1: a quote is not closed".to_string()
      ),
    ]
  );
}
