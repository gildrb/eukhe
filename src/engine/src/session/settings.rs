use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::harness::define::define_extension;
use eukhe_durable::harness::types::{
  BackgroundMargin, ConversationStreamOptions, Extension, HarnessSettings, HarnessSettingsSource,
  PartialCompactionPolicy, PartialRetryPolicy, QueueMode, ThresholdTokens,
};
use eukhe_durable::harness::Conversation;
use eukhe_durable::session::SessionResult;
use eukhe_platform::file_stamp::{stamp, FileStamp};
use eukhe_types::cvar::{Aliases, Binds, Command};
use eukhe_types::pi_ai::{Model, ModelThinkingLevel, Transport};
use futures::future::BoxFuture;
use futures::FutureExt;

use crate::execution::rlm::CustomNotice;
use crate::resources::settings::cvar::{AgentLayer, CvarError, CvarWriteError, Target};
use crate::resources::settings::types::{QueueModeSetting, TransportSetting};
use crate::resources::settings::{
  project_root, RetiredSetting, SettingsError, SettingsManager, SettingsScope, CONFIG_DIR_NAME,
};
use crate::session::cvar_agent::{AgentState, CvarAgent};
use crate::session::deps::{HostDeps, OpenedSession, ServiceStop};

struct Snapshot {
  stamps: Vec<Option<FileStamp>>,
  manager: SettingsManager,
}

impl Snapshot {
  fn read(cwd: &Path, agent_dir: &Path, paths: &[PathBuf]) -> Self {
    Self {
      stamps: paths.iter().map(|path| stamp(path)).collect(),
      manager: SettingsManager::create(cwd, agent_dir),
    }
  }
}

struct Loaded {
  stamps: Vec<Option<FileStamp>>,
  manager: Arc<SettingsManager>,
  harness: Arc<HarnessSettings>,
  aliases: Aliases,
}

#[derive(Clone)]
struct Agent {
  agent: CvarAgent,
  state: AgentState,
}

struct State {
  agent: Agent,
  loaded: Loaded,
  notices: Notices,
}

#[derive(Default)]
struct Notices {
  queued: HashSet<(SettingsScope, String)>,
  unshown: Vec<SettingsError>,
  retired_queued: HashSet<RetiredSetting>,
  retired: Vec<RetiredSetting>,
}

impl Notices {
  fn report<I>(&mut self, errors: I, owned: impl Fn(I::Item) -> SettingsError) -> bool
  where
    I: IntoIterator,
    I::Item: std::borrow::Borrow<SettingsError>,
  {
    let before = self.unshown.len();
    for error in errors {
      let borrowed: &SettingsError = std::borrow::Borrow::borrow(&error);
      let key = (borrowed.scope, borrowed.message.clone());
      if self.queued.insert(key) {
        self.unshown.push(owned(error));
      }
    }
    self.unshown.len() > before
  }

  fn note(&mut self, manager: &SettingsManager) -> bool {
    let before = (self.unshown.len(), self.retired.len());
    self.report(manager.errors().iter(), SettingsError::clone);
    for setting in manager.unnamed_retired() {
      if self.retired_queued.insert(setting) {
        self.retired.push(setting);
      }
    }
    (self.unshown.len(), self.retired.len()) != before
  }
}

pub struct EukheSettings {
  cwd: PathBuf,
  agent_dir: PathBuf,
  paths: Vec<PathBuf>,
  follow_ups_at_once: bool,
  state: Mutex<State>,
  unshown_ready: Arc<tokio::sync::Notify>,
}

impl EukheSettings {
  #[must_use]
  pub fn new(cwd: impl Into<PathBuf>, agent_dir: impl Into<PathBuf>) -> Self {
    Self::open(cwd.into(), agent_dir.into(), CvarAgent::Root, |_| false)
  }

  #[must_use]
  pub fn chat_memory_root(cwd: impl Into<PathBuf>, agent_dir: impl Into<PathBuf>) -> Self {
    Self::open(cwd.into(), agent_dir.into(), CvarAgent::Root, |_| true)
  }

  pub(crate) fn configured_chat_root(cwd: &Path, agent_dir: &Path) -> (Self, bool) {
    let settings = Self::open(
      cwd.to_owned(),
      agent_dir.to_owned(),
      CvarAgent::Root,
      SettingsManager::get_memory_chat,
    );
    let chat_memory = settings.follow_ups_at_once;
    (settings, chat_memory)
  }

  #[must_use]
  pub fn with_agent(
    cwd: impl Into<PathBuf>,
    agent_dir: impl Into<PathBuf>,
    agent: CvarAgent,
  ) -> Self {
    Self::open(cwd.into(), agent_dir.into(), agent, |_| false)
  }

  fn open(
    cwd: PathBuf,
    agent_dir: PathBuf,
    agent: CvarAgent,
    follow_ups_at_once: impl FnOnce(&SettingsManager) -> bool,
  ) -> Self {
    let project = project_root(&cwd, &agent_dir).join(CONFIG_DIR_NAME);
    let mut paths = vec![
      agent_dir.join("settings.json"),
      project.join("settings.json"),
      agent_dir.join("config.cfg"),
      project.join("config.cfg"),
    ];
    paths.extend(
      agent
        .profile_files()
        .iter()
        .map(|file| agent_dir.join(file)),
    );
    let agent = Agent {
      agent,
      state: AgentState::default(),
    };
    let snapshot = Snapshot::read(&cwd, &agent_dir, &paths);
    let follow_ups_at_once = follow_ups_at_once(&snapshot.manager);
    let loaded = load(snapshot, &agent, follow_ups_at_once);
    let mut notices = Notices::default();
    notices.note(&loaded.manager);
    Self {
      cwd,
      agent_dir,
      paths,
      follow_ups_at_once,
      state: Mutex::new(State {
        agent,
        loaded,
        notices,
      }),
      unshown_ready: Arc::new(tokio::sync::Notify::new()),
    }
  }

  #[must_use]
  pub fn cwd(&self) -> &Path {
    &self.cwd
  }

  #[must_use]
  pub fn agent_dir(&self) -> &Path {
    &self.agent_dir
  }

  #[must_use]
  pub(crate) fn watched(&self) -> &[PathBuf] {
    &self.paths
  }

  #[must_use]
  pub fn manager(&self) -> Arc<SettingsManager> {
    Arc::clone(&self.refresh().loaded.manager)
  }

  #[must_use]
  pub fn harness(&self) -> Arc<HarnessSettings> {
    Arc::clone(&self.refresh().loaded.harness)
  }

  #[must_use]
  pub fn agent(&self) -> CvarAgent {
    self.lock().agent.agent.clone()
  }

  #[must_use]
  pub fn agent_state(&self) -> AgentState {
    self.lock().agent.state.clone()
  }

  pub fn set_agent_state(&self, state: AgentState) {
    let mut guard = self.lock();
    if guard.agent.state == state && self.files_unchanged(&guard.loaded) {
      return;
    }
    guard.agent.state = state;
    self.reload(&mut guard);
  }

  fn files_unchanged(&self, loaded: &Loaded) -> bool {
    self
      .paths
      .iter()
      .map(|path| stamp(path))
      .eq(loaded.stamps.iter().copied())
  }

  fn reload(&self, guard: &mut State) {
    let loaded = load(
      Snapshot::read(&self.cwd, &self.agent_dir, &self.paths),
      &guard.agent,
      self.follow_ups_at_once,
    );
    self.install(guard, loaded);
  }

  /// # Errors
  pub fn plan(&self, commands: &[Command]) -> Result<Option<AgentState>, CvarError> {
    let guard = self.refresh();
    let mut cvars = guard.loaded.manager.cvars().clone();
    let mut aliases = guard.loaded.aliases.clone();
    let mut binds = Binds::default();
    if let Some(error) = cvars
      .execute(Target::Sets, commands, &mut aliases, &mut binds)
      .into_iter()
      .next()
    {
      return Err(error);
    }
    let (mut own, _in_manager_errors) = guard.agent.state.alias_table();
    for (name, body) in aliases.iter() {
      if guard.loaded.aliases.body(name) != Some(body) {
        own.define(name.to_string(), body.to_vec());
      }
    }
    let state = AgentState::new(&cvars.agent().sets, &own);
    Ok((state != guard.agent.state).then_some(state))
  }

  /// # Errors
  pub fn run_global(&self, commands: &[Command]) -> Result<(), CvarWriteError> {
    let written = SettingsManager::create(&self.cwd, &self.agent_dir).run_global(commands);
    let agent = self.lock().agent.clone();
    let loaded = load(
      Snapshot::read(&self.cwd, &self.agent_dir, &self.paths),
      &agent,
      self.follow_ups_at_once,
    );
    let mut guard = self.lock();
    if guard.agent.state == agent.state {
      self.install(&mut guard, loaded);
    }
    written
  }

  #[must_use]
  pub fn take_unshown_errors(&self) -> Vec<SettingsError> {
    std::mem::take(&mut self.lock().notices.unshown)
  }

  #[must_use]
  pub fn take_unnamed_retired(&self) -> Vec<RetiredSetting> {
    let mut guard = self.lock();
    let queued = std::mem::take(&mut guard.notices.retired);
    let unnamed = guard.loaded.manager.unnamed_retired();
    queued
      .into_iter()
      .filter(|setting| unnamed.contains(setting))
      .collect()
  }

  pub fn note_retired_named(&self, settings: &[RetiredSetting]) {
    self.lock().loaded.manager.note_retired_named(settings);
  }

  #[must_use]
  pub fn unshown_ready(&self) -> Arc<tokio::sync::Notify> {
    Arc::clone(&self.unshown_ready)
  }

  pub fn report(&self, errors: impl IntoIterator<Item = SettingsError>) {
    let mut guard = self.lock();
    if guard.notices.report(errors, |error| error) {
      self.unshown_ready.notify_one();
    }
  }

  fn install(&self, state: &mut State, loaded: Loaded) {
    if state.notices.note(&loaded.manager) {
      self.unshown_ready.notify_one();
    }
    state.loaded = loaded;
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, State> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn refresh(&self) -> std::sync::MutexGuard<'_, State> {
    let mut guard = self.lock();
    if !self.files_unchanged(&guard.loaded) {
      self.reload(&mut guard);
    }
    guard
  }
}

impl HarnessSettingsSource for EukheSettings {
  fn current(&self) -> Arc<HarnessSettings> {
    self.harness()
  }
}

pub const SETTINGS_EXTENSION: &str = "eukhe.settings";

pub const SETTINGS_ERROR_CUSTOM_TYPE: &str = "eukhe.settings_error";

#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  deps.add_service(Box::new(start));
  define_extension(Extension::named(SETTINGS_EXTENSION))
}

fn start(opened: OpenedSession) -> BoxFuture<'static, SessionResult<Option<ServiceStop>>> {
  async move {
    let settings = Arc::clone(&opened.deps.settings);
    let ready = settings.unshown_ready();
    let main = opened.main.clone();
    crate::session::service_task::start(&opened.harness, [], move |task_close| async move {
      loop {
        show_errors(&main, &settings.take_unshown_errors()).await;
        let retired = settings.take_unnamed_retired();
        if show_retired(&main, &retired).await {
          settings.note_retired_named(&retired);
        }
        tokio::select! {
            () = ready.notified() => {}
            () = task_close.notified() => break,
        }
      }
    })
  }
  .boxed()
}

fn scope_name(scope: SettingsScope) -> &'static str {
  match scope {
    SettingsScope::Global => "global",
    SettingsScope::Project => "project",
  }
}

fn settings_error_text(errors: &[SettingsError]) -> String {
  let mut text = "Settings errors (the rest of the settings apply):".to_string();
  for error in errors {
    let _ = write!(text, "\n- {}: {}", scope_name(error.scope), error.message);
  }
  text
}

fn retired_text(retired: &[RetiredSetting]) -> String {
  let mut text = "Settings no longer used (ignored):".to_string();
  for setting in retired {
    let _ = write!(
      text,
      "\n- {}: settings.json: `{}`",
      scope_name(setting.scope),
      setting.id
    );
  }
  text
}

#[tracing::instrument(skip_all, fields(errors = errors.len()))]
async fn show_errors(main: &Conversation, errors: &[SettingsError]) {
  if !errors.is_empty() {
    submit_row(main, settings_error_text(errors)).await;
  }
}

#[tracing::instrument(skip_all, fields(retired = retired.len()))]
async fn show_retired(main: &Conversation, retired: &[RetiredSetting]) -> bool {
  !retired.is_empty() && submit_row(main, retired_text(retired)).await
}

async fn submit_row(main: &Conversation, text: String) -> bool {
  let notice = CustomNotice::new(SETTINGS_ERROR_CUSTOM_TYPE, text, true, None);
  match notice.submit(main, &BACKGROUND_CONTEXT).await {
    Ok(()) => true,
    Err(error) => {
      tracing::warn!(%error, "settings row not delivered");
      false
    }
  }
}

fn load(snapshot: Snapshot, agent: &Agent, follow_ups_at_once: bool) -> Loaded {
  let Snapshot {
    stamps,
    mut manager,
  } = snapshot;
  let (profile, profile_aliases, errors) = manager.read_profile(&agent.agent.profile_files());
  manager.push_errors(errors);
  let (own_aliases, alias_errors) = agent.state.alias_table();
  manager.push_errors(alias_errors);
  let mut aliases = manager.aliases().clone();
  for (name, body) in profile_aliases.iter().chain(own_aliases.iter()) {
    aliases.define(name.to_string(), body.to_vec());
  }
  let mut family: Vec<AgentLayer> = agent.agent.inherited().to_vec();
  family.push(AgentLayer {
    profile,
    sets: agent.state.sets.clone(),
  });
  manager.set_family(family);
  let mut harness = harness_settings(&manager);
  if follow_ups_at_once {
    harness.follow_up_mode = Some(QueueMode::All);
  }
  Loaded {
    stamps,
    manager: Arc::new(manager),
    harness: Arc::new(harness),
    aliases,
  }
}

#[must_use]
pub fn harness_settings(manager: &SettingsManager) -> HarnessSettings {
  let stream = ConversationStreamOptions {
    transport: manager.get_stream_transport().map(transport),
    timeout_ms: manager.get_provider_timeout_ms().map(u64_to_f64),
    stream_idle_timeout_ms: manager.get_stream_idle_timeout_ms().map(u64_to_f64),
    stream_repeat_limit: manager.get_stream_repeat_limit(),
    ..ConversationStreamOptions::default()
  };
  HarnessSettings {
    extensions: None,
    stream: Some(stream),
    retry: Some(PartialRetryPolicy {
      enabled: Some(manager.get_retry_enabled()),
      max_retries: Some(u32::try_from(manager.get_retry_max_retries()).unwrap_or(u32::MAX)),
      base_delay_ms: Some(u64_to_f64(manager.get_retry_base_delay_ms())),
      max_agent_delay_ms: Some(u64_to_f64(manager.get_max_retry_delay_ms())),
    }),
    stream_retries: Some(manager.get_model_stream_retries()),
    compaction: Some(PartialCompactionPolicy {
      enabled: Some(manager.get_compaction_enabled()),
      reserve_tokens: manager.get_compaction_reserve_tokens_opt().map(u64_to_f64),
      trigger_tokens: manager.get_compaction_trigger_tokens_opt().map(u64_to_f64),
      keep_recent_tokens: Some(u64_to_f64(manager.get_compaction_keep_recent_tokens())),
      background: Some(BackgroundMargin::WindowPercent(10.0)),
      token_count: Some(if manager.get_compaction_provider_token_count() {
        ThresholdTokens::Provider
      } else {
        ThresholdTokens::Local
      }),
      max_request_ms: Some(u64_to_f64(manager.get_compaction_max_request_ms())),
    }),
    progress: None,
    tool_execution: None,
    steering_mode: Some(queue_mode(manager.get_steering_mode())),
    follow_up_mode: Some(queue_mode(manager.get_follow_up_mode())),
    context_retention_ms: None,
    document_retention_ms: None,
    max_tool_rounds: Some(manager.get_max_tool_rounds()),
    request_resends: Some(manager.get_retry_max_resends()),
    privacy_anonymize_remote: Some(manager.get_privacy_anonymize_remote()),
    privacy_terms: Some(manager.get_privacy_terms()),
  }
}

#[allow(clippy::cast_precision_loss)] // Reason: settings values are JS numbers (far below 2^53).
fn u64_to_f64(value: u64) -> f64 {
  value as f64
}

fn queue_mode(mode: QueueModeSetting) -> QueueMode {
  match mode {
    QueueModeSetting::All => QueueMode::All,
    QueueModeSetting::OneAtATime => QueueMode::OneAtATime,
  }
}

fn transport(setting: TransportSetting) -> Transport {
  match setting {
    TransportSetting::Auto => Transport::Auto,
    TransportSetting::Sse => Transport::Sse,
    TransportSetting::WebSocket => Transport::Websocket,
    TransportSetting::WebSocketCached => Transport::WebsocketCached,
  }
}

#[must_use]
pub fn default_thinking_level(manager: &SettingsManager) -> ModelThinkingLevel {
  manager
    .get_default_thinking_level()
    .unwrap_or(ModelThinkingLevel::Medium)
}

#[must_use]
pub fn carried_thinking_level(
  current: Option<&Model>,
  level: ModelThinkingLevel,
  default: impl FnOnce() -> ModelThinkingLevel,
) -> ModelThinkingLevel {
  if current.is_some_and(|model| model.reasoning) {
    level
  } else {
    default()
  }
}

#[test]
fn chat_memory_uses_the_base_setting_before_agent_profiles() -> std::io::Result<()> {
  let dir = tempfile::tempdir()?;
  let agent = dir.path();
  let cwd = agent.join("cwd");
  std::fs::create_dir(agent.join("agents"))?;
  std::fs::write(
    agent.join("settings.json"),
    r#"{"followUpMode":"one-at-a-time"}"#,
  )?;
  for (base, profile) in [(true, false), (false, true)] {
    std::fs::write(
      agent.join("config.cfg"),
      format!("set memory.chat {base}\n"),
    )?;
    std::fs::write(
      agent.join("agents/main.cfg"),
      format!("set memory.chat {profile}\n"),
    )?;
    let (settings, enabled) = EukheSettings::configured_chat_root(&cwd, agent);
    assert_eq!(enabled, base);
    assert_eq!(settings.manager().get_memory_chat(), profile);
    assert_eq!(
      settings.harness().follow_up_mode == Some(QueueMode::All),
      base
    );
  }
  Ok(())
}

#[test]
fn unchanged_agent_state_reuses_settings_until_a_file_changes() -> std::io::Result<()> {
  let dir = tempfile::tempdir()?;
  let settings = EukheSettings::new(dir.path().join("cwd"), dir.path());
  let manager = settings.manager();
  settings.set_agent_state(AgentState::default());
  assert!(Arc::ptr_eq(&manager, &settings.manager()));
  std::fs::write(dir.path().join("settings.json"), r#"{"theme":"light"}"#)?;
  settings.set_agent_state(AgentState::default());
  let guard = settings.lock();
  assert_eq!(guard.loaded.manager.get_theme().as_deref(), Some("light"));
  Ok(())
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
