use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::models::{
  clamp_thinking_level, create_models as create_pi_models, CreateModelsOptions, Models,
};
use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, JsonValue};
use eukhe_durable::env::{CreationModes, NativeExecutionEnv, NativeExecutionEnvOptions};
use eukhe_durable::errors::StorageError;
use eukhe_durable::harness::agent::AGENT_DOC;
use eukhe_durable::harness::registry::Registry;
use eukhe_durable::harness::types::{
  AgentChange, AgentState, FieldChange, HarnessOptions, ReportFn,
};
use eukhe_durable::harness::{watch_events, AgentEventStream, Conversation, Harness, RootOptions};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::storage::jsonl::{CommitHistory, JsonlStorage, JsonlStorageOptions};
use eukhe_durable::storage::MemoryStorage;
use eukhe_durable::types::{
  ConversationId, DocumentReader, DocumentReaderExt, Storage, ROOT_CONVERSATION_ID,
};
use eukhe_types::budget::{BudgetReport, RunLimits};

use crate::budget::{self, BudgetGate, BudgetScope};
use crate::execution::env::env_factory;
use crate::execution::kernel::python_skills::kernel_python_skills;
use crate::execution::rlm::kernel_unavailable_notice;
use crate::providers::models::roles::role_model;
use crate::resources::settings::{SettingsError, SettingsManager, SettingsScope};
use crate::resources::{load_resources, LoadedResources, ResourceLoaderOptions};
use crate::session::admission::local_admission;
use crate::session::admission_gate::{wrap_models_with_admission, AdmissionGate};
use crate::session::context::compaction::auxiliary_model::show_notice_row;
use crate::session::cvar_agent::{load_agent_state, read_agent_state};
use crate::session::deps::{
  HostDeps, OpenedSession, ResolvedServices, ServiceStop, SessionConfig, SessionStorage, StoredWork,
};
use crate::session::models::provider::ProviderRuntime;
use crate::session::models::{
  catalog_models, create_models, resolve_model_backup_references, resolve_open_model, ModelsError,
  ThinkingRequest, DEFAULT_MODEL_NOTICE_CUSTOM_TYPE,
};
use crate::session::observe;
use crate::session::observe::semantic_edges::{
  wrap_stream_fn, wrap_stream_simple_fn, SemanticEdgeRecorder,
};
use crate::session::registry::create_eukhe_registry;
use crate::session::settings::{default_thinking_level, EukheSettings};
use crate::session::state_tree::LiveStateTree;
use crate::storage::main_conversation::{
  main_conversation, main_conversation_id, set_main_conversation,
};
use crate::storage::recovery::{check_project, recover};
use crate::storage::{ImportError, RecoveredSession, SessionLocation};
use eukhe_types::model_roles::ModelRole;

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
  #[error("failed to import legacy session {}: {source}", path.display())]
  Import {
    path: PathBuf,
    #[source]
    source: ImportError,
  },
  #[error("failed to open session storage {}: {source}", dir.display())]
  Storage {
    dir: PathBuf,
    #[source]
    source: StorageError,
  },
  #[error("failed to load session resources: {0:#}")]
  Resources(anyhow::Error),
  #[error(transparent)]
  Budget(#[from] budget::BudgetError),
  #[error(transparent)]
  Models(#[from] ModelsError),
  #[error(transparent)]
  Harness(#[from] SessionError),
}

pub struct EukheSession {
  owner: SessionOwner,
  session_id: String,
  harness: Harness,
  opened_from: Option<RecoveredSession>,
  root: Conversation,
  main: Mutex<Conversation>,
  registry: Registry,
  stops: Mutex<Vec<ServiceStop>>,
  state_tree: Arc<LiveStateTree>,
  cvar_gate: tokio::sync::Mutex<()>,
}

impl EukheSession {
  #[must_use]
  pub fn opened_from(&self) -> Option<&RecoveredSession> {
    self.opened_from.as_ref()
  }

  #[must_use]
  pub fn harness(&self) -> &Harness {
    &self.harness
  }

  #[must_use]
  pub fn session_id(&self) -> &str {
    &self.session_id
  }

  #[must_use]
  pub fn root(&self) -> &Conversation {
    &self.root
  }

  #[must_use]
  pub fn main(&self) -> Conversation {
    self
      .main
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone()
  }

  /// # Errors
  /// Rejects foreign conversations before resolving their session-local IDs.
  pub fn conversation_id(&self, conversation: &Conversation) -> SessionResult<ConversationId> {
    if !conversation.same_session(self.root()) {
      return Err(SessionError::error(
        "The conversation belongs to another session",
      ));
    }
    Ok(conversation.id())
  }

  /// # Errors
  /// Returns an error if the conversation is foreign or the stream cannot be opened.
  pub async fn watch_events(
    &self,
    conversation: &Conversation,
    cx: &Context,
  ) -> SessionResult<AgentEventStream> {
    watch_events(self.harness(), self.conversation_id(conversation)?, cx).await
  }

  /// # Errors
  pub async fn set_main(&self, conversation: &Conversation, cx: &Context) -> SessionResult<()> {
    let id = self.conversation_id(conversation)?;
    self
      .harness
      .commit(
        move |tx| async move { set_main_conversation(&tx, id).await },
        cx,
      )
      .await?;
    *self.main.lock().unwrap_or_else(PoisonError::into_inner) = conversation.clone();
    load_agent_state(self, cx).await
  }

  /// # Errors
  pub async fn reload_main(&self, cx: &Context) -> SessionResult<Conversation> {
    let main = main_conversation(&self.harness, cx).await?;
    *self.main.lock().unwrap_or_else(PoisonError::into_inner) = main.clone();
    load_agent_state(self, cx).await?;
    Ok(main)
  }

  pub(crate) fn cvar_gate(&self) -> &tokio::sync::Mutex<()> {
    &self.cvar_gate
  }

  #[must_use]
  pub fn registry(&self) -> &Registry {
    &self.registry
  }

  #[must_use]
  pub fn deps(&self) -> &Arc<HostDeps> {
    &self.owner.deps
  }

  #[must_use]
  pub fn state_tree(&self) -> &LiveStateTree {
    &self.state_tree
  }

  #[must_use]
  pub fn budget(&self) -> Arc<BudgetGate> {
    Arc::clone(&self.deps().budget)
  }

  /// # Errors
  /// Returns an error if the main run cannot be read or its limits cannot be set.
  pub async fn set_budget(
    &self,
    limits: RunLimits,
    scope: BudgetScope,
    cx: &Context,
  ) -> anyhow::Result<BudgetReport> {
    self
      .change_budget(budget::BudgetChange::Set(limits, scope), cx)
      .await
      .map_err(|error| match error {
        budget::BudgetChangeError::Session(error) => error.into(),
        budget::BudgetChangeError::Decode(error) => error.into(),
        budget::BudgetChangeError::Run(error) => error.into(),
        budget::BudgetChangeError::Task(error) => error.into(),
      })
  }

  #[must_use]
  pub fn checks(
    &self,
  ) -> tokio::sync::broadcast::Receiver<eukhe_types::daemon::agent_tree::CheckProgress> {
    self.deps().checks.subscribe()
  }

  #[must_use]
  pub fn turn_snapshots(&self) -> Option<Arc<crate::storage::undo::TurnSnapshots>> {
    self.deps().turn_snapshots.clone()
  }

  /// # Errors
  pub async fn close(&self, cx: &Context) -> SessionResult<()> {
    self.deps().begin_close().await;
    let stops = std::mem::take(&mut *self.stops.lock().unwrap_or_else(PoisonError::into_inner));
    for stop in stops.into_iter().rev() {
      stop().await;
    }
    self.deps().harness.clear();
    self.harness.close(cx).await?;
    self.deps().budget.close();
    Ok(())
  }
}

struct SessionOwner {
  deps: Arc<HostDeps>,
}

impl Drop for SessionOwner {
  fn drop(&mut self) {
    self.deps.harness.clear();
    self.deps.budget.close();
  }
}

impl SessionConfig {
  pub fn open_with_chat_memory_setting(
    self,
    cx: &Context,
    memory: fn(&SessionConfig) -> crate::session::memory::Memory,
  ) -> impl std::future::Future<Output = Result<EukheSession, OpenError>> + '_ {
    open(self, cx, Some(memory))
  }
}

/// # Errors
pub async fn open_session(config: SessionConfig, cx: &Context) -> Result<EukheSession, OpenError> {
  open(config, cx, None).await
}

async fn open(
  mut config: SessionConfig,
  cx: &Context,
  memory: Option<fn(&SessionConfig) -> crate::session::memory::Memory>,
) -> Result<EukheSession, OpenError> {
  let stored_work = config.stored_work;
  let OpenedStorage {
    storage,
    storage_dir,
    jsonl,
    opened_from,
  } = open_storage(&config, cx).await?;
  let settings = Arc::new(if config.memory.is_some() && config.role.is_root() {
    EukheSettings::chat_memory_root(&config.cwd, &config.agent_dir)
  } else if let Some(memory) = memory.filter(|_| config.role.is_root()) {
    let (settings, enabled) = EukheSettings::configured_chat_root(&config.cwd, &config.agent_dir);
    config.memory = enabled.then(|| memory(&config));
    settings
  } else {
    EukheSettings::with_agent(&config.cwd, &config.agent_dir, config.cvar_agent.clone())
  });
  let manager = settings.manager();
  let parent = config.role.parent.clone();
  let loading = async {
    let (mcp_errors, resources) = load_session_resources(&config, &manager);
    let (models, accounts) = if let Some(models) = &config.models {
      (session_local_models(models), None)
    } else {
      let loaded = create_models(&config.agent_dir);
      settings.report(loaded.diagnostics.into_iter().map(|message| SettingsError {
        scope: SettingsScope::Global,
        message,
      }));
      (loaded.models, Some(loaded.accounts))
    };
    settings.report(mcp_errors);
    let backups = manager.get_model_backups();
    if !backups.is_empty() {
      let chat = role_model(manager.cvars(), ModelRole::Chat);
      let all = models.provider_models(None);
      let (_, diagnostics) =
        resolve_model_backup_references(backups, || catalog_models(&all), chat.provider_model());
      if !diagnostics.is_empty() {
        settings.report(diagnostics.into_iter().map(|message| SettingsError {
          scope: SettingsScope::Global,
          message,
        }));
      }
    }
    let ledger_path = storage_dir.as_deref().and_then(|dir| {
      observe::semantic_edges::semantic_edge_ledger_path(
        parent.as_ref().and_then(|_| dir.parent()),
        session_artifact_dir_for_log(dir).as_deref(),
      )
    });
    let semantic_edges = Arc::new(observe::semantic_edges::SemanticEdgeRecorder::open(
      observe::semantic_edges::SemanticEdgeIdentity {
        session_id: config.session_id.clone(),
        ledger_path,
        parent_session_id: parent.as_ref().map(|parent| parent.session_id.clone()),
        spawned_by_request_id: parent
          .as_ref()
          .and_then(|parent| parent.spawned_by_request_id.clone()),
      },
    ));
    let loaded = loaded_resources(resources).await?;
    let gate = {
      let agent_dir = config.agent_dir.clone();
      let session_id = config.session_id.clone();
      let parent = parent.as_ref().map(|parent| parent.session_id.clone());
      tokio::task::spawn_blocking(move || {
        BudgetGate::open(&agent_dir, &session_id, parent.as_deref())
      })
      .await
      .map_err(|error| {
        OpenError::Resources(anyhow::anyhow!("opening the budget ledger failed: {error}"))
      })??
    };
    Ok::<_, OpenError>((models, accounts, semantic_edges, loaded, gate))
  };
  let (kernel_unavailable, loading) = tokio::join!(
    kernel_unavailable_notice::probe(config.kernel_python.as_deref(), &manager),
    loading,
  );
  let (models, accounts, semantic_edges, loaded, gate) = loading?;
  let deps = Arc::new(HostDeps::new(
    &config,
    ResolvedServices {
      budget: gate,
      storage_dir,
      settings: Arc::clone(&settings),
      models: models.clone(),
      resources: Arc::new(loaded.resources),
      generic_mcp_servers: loaded.generic_mcp_servers,
      mcp: loaded.mcp,
      python_skills: loaded.python_skills,
      semantic_edges: Arc::clone(&semantic_edges),
      kernel_unavailable,
    },
  ));
  let owner = SessionOwner {
    deps: Arc::clone(&deps),
  };
  crate::orchestration::jobs::install(&deps);
  budget::install(&deps, config.run_kind);
  let admission = config.admission.clone().unwrap_or_else(|| {
    let settings = Arc::clone(&settings);
    local_admission(move || settings.manager().get_admission_limits())
  });
  wrap_models_with_admission(
    &models,
    &AdmissionGate::new(
      admission,
      Arc::clone(&settings),
      config.admission_state.clone(),
    ),
    &deps.budget,
  );
  if let Some(accounts) = accounts {
    let _ = ProviderRuntime::install(&models, &deps, accounts);
  }
  wrap_models_with_semantic_edges(&models, &semantic_edges);
  let registry = create_eukhe_registry(&deps)?;

  let session_id = config.session_id.clone();
  let on_report: ReportFn = Arc::new(move |error: SessionError| {
    tracing::warn!(session_id = %session_id, error = %error, "durable harness report");
  });
  let mut options = HarnessOptions::new(models.clone(), Arc::new(registry.clone()));
  options.settings = Some(Arc::<EukheSettings>::clone(&settings));
  options.env = Some(env_factory(&config.cwd));
  options.now.clone_from(&config.now);
  options.on_report = Some(on_report);
  let budget = Arc::clone(&deps.budget);
  options.lost_request_cost = Some(Arc::new(move |key: &str| budget.lost_request_cost(key)));
  let harness = Harness::open(storage, options, cx).await?;
  let state_tree = match LiveStateTree::start(&harness, || {
    jsonl
      .as_deref()
      .map_or_default(JsonlStorage::take_tree_history)
  }) {
    Ok(state_tree) => Arc::new(state_tree),
    Err(error) => {
      close_after_failure(&harness, cx).await;
      return Err(error.into());
    }
  };
  let _ = deps.state_tree.set(Arc::downgrade(&state_tree));

  let opened = async {
    let (root, root_notice) = open_root(
      &harness,
      &config,
      &models,
      &manager,
      opened_from.is_some(),
      cx,
    )
    .await?;
    let main = main_conversation(&harness, cx).await?;
    settings.set_agent_state(read_agent_state(&harness, &main, cx).await?);
    let main_notice = settle_main_agent(&harness, &main, &config, &models, &manager, cx).await?;
    Ok::<_, OpenError>((root, main, root_notice, main_notice))
  };
  let (root, main, root_notice, main_notice) = match opened.await {
    Ok(opened) => opened,
    Err(error) => {
      close_after_failure(&harness, cx).await;
      return Err(error);
    }
  };
  deps.harness.set(harness.clone(), root.clone());
  if let Err(error) = crate::orchestration::children::reconcile(&deps.budget, &harness, cx).await {
    tracing::warn!(%error, "giving back the budgets of ended children");
  }
  if let Err(error) = crate::orchestration::children::dispatch_queued(&harness, main.id(), cx).await
  {
    tracing::warn!(%error, "dispatching queued worker assignments");
  }
  let session = EukheSession {
    harness: harness.clone(),
    session_id: config.session_id.clone(),
    opened_from,
    root: root.clone(),
    main: Mutex::new(main),
    registry,
    owner,
    stops: Mutex::new(Vec::new()),
    state_tree,
    cvar_gate: tokio::sync::Mutex::new(()),
  };
  for start in deps.take_services() {
    let started = start(OpenedSession {
      harness: harness.clone(),
      root: root.clone(),
      main: session.main(),
      deps: Arc::clone(&deps),
      stored_work,
    })
    .await;
    match started {
      Ok(Some(stop)) => session
        .stops
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(stop),
      Ok(None) => {}
      Err(error) => {
        if let Err(close_error) = session.close(cx).await {
          tracing::warn!(error = %close_error, "closing a session that failed to start");
        }
        return Err(error.into());
      }
    }
  }
  let stopped = match stored_work {
    StoredWork::Resume => None,
    StoredWork::Stop => Some(session.main().abort_unresumed(
      eukhe_durable::harness::types::ConversationAbortOptions::default(),
      cx,
    )),
  };
  let resumed = if let Some(stopped) = stopped {
    match harness.resume() {
      Ok(()) => stopped.await,
      Err(error) => Err(error),
    }
  } else {
    harness.resume()
  };
  if let Err(error) = resumed {
    if let Err(close_error) = session.close(cx).await {
      tracing::warn!(error = %close_error, "closing a session that failed to resume");
    }
    return Err(error.into());
  }
  let mut notices = root_notice
    .into_iter()
    .chain(main_notice)
    .collect::<Vec<_>>();
  notices.dedup();
  for notice in notices {
    show_notice_row(
      &session.main(),
      DEFAULT_MODEL_NOTICE_CUSTOM_TYPE,
      notice,
      cx,
    )
    .await;
  }
  if config.role.is_root() && deps.kernel_unavailable.is_none() {
    eukhe_platform::kernel_notice::forget(&deps.agent_dir);
  }
  Ok(session)
}

fn wrap_models_with_semantic_edges(models: &Models, recorder: &Arc<SemanticEdgeRecorder>) {
  for provider in models.get_providers() {
    let mut provider = (*provider).clone();
    provider.stream = wrap_stream_fn(Arc::clone(recorder), provider.stream);
    provider.stream_simple = wrap_stream_simple_fn(Arc::clone(recorder), provider.stream_simple);
    models.set_provider(provider);
  }
}

fn session_local_models(shared: &Models) -> Models {
  let models = create_pi_models(CreateModelsOptions::default());
  for provider in shared.get_providers() {
    models.set_provider((*provider).clone());
  }
  models
}

struct OpenedStorage {
  storage: Arc<dyn Storage>,
  storage_dir: Option<PathBuf>,
  jsonl: Option<Arc<JsonlStorage>>,
  opened_from: Option<RecoveredSession>,
}

async fn check_saved_project(
  reader: &dyn DocumentReader,
  project: &std::path::Path,
  cx: &Context,
) -> SessionResult<()> {
  let main = main_conversation_id(reader, cx).await?;
  if let Some(value) = reader.snapshot(&AGENT_DOC, main, cx).await? {
    let state: AgentState = from_json(&JsonValue::Object(value)).map_err(SessionError::other)?;
    if let Some(stored) = state.cwd {
      check_project(&stored, project).await?;
    }
  }
  Ok(())
}

async fn open_storage(config: &SessionConfig, cx: &Context) -> Result<OpenedStorage, OpenError> {
  let project =
    (config.run_kind == eukhe_types::budget::RunKind::Sdk).then_some(config.cwd.as_path());
  let (dir, fsync, opened_from) = match &config.storage {
    SessionStorage::Memory => {
      return Ok(OpenedStorage {
        storage: Arc::new(MemoryStorage::new()),
        storage_dir: None,
        jsonl: None,
        opened_from: None,
      });
    }
    SessionStorage::Jsonl { dir, fsync } => {
      let dir = config.cwd.join(dir);
      let source = recover(&dir, None, Some(&config.session_id), project, cx).await?;
      (dir, *fsync, source)
    }
    SessionStorage::Saved { location, fsync } => {
      let path = std::path::absolute(location.path()).map_err(|error| OpenError::Storage {
        dir: location.storage_dir(),
        source: StorageError::failed(error),
      })?;
      let location = match location {
        SessionLocation::Durable(_) => SessionLocation::Durable(path),
        SessionLocation::Legacy(_) => SessionLocation::Legacy(path),
      };
      let Some(source) = location.recover_for_project(project, cx).await? else {
        return Err(OpenError::Storage {
          dir: location.storage_dir(),
          source: StorageError::failed(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Session not found: {}", location.path().display()),
          )),
        });
      };
      (location.storage_dir(), *fsync, Some(source))
    }
  };
  let fs = Arc::new(NativeExecutionEnv::new(NativeExecutionEnvOptions {
    cwd: config.cwd.to_string_lossy().into_owned(),
    creation: CreationModes::Private,
    ..NativeExecutionEnvOptions::default()
  }));
  let storage_error = |source| OpenError::Storage {
    dir: dir.clone(),
    source,
  };
  let directory = dir.to_str().ok_or_else(|| {
    storage_error(StorageError::failed(std::io::Error::new(
      std::io::ErrorKind::InvalidInput,
      "session storage path is not UTF-8",
    )))
  })?;
  let storage = JsonlStorage::open_native(
    directory,
    fs,
    cx,
    JsonlStorageOptions {
      fsync,
      history: CommitHistory::StateTree,
    },
    if let Some(project) = project {
      Some(Box::new(move |reader| {
        Box::pin(async move {
          check_saved_project(&*reader, project, cx)
            .await
            .map_err(StorageError::failed)
        })
      }))
    } else {
      None
    },
  )
  .await
  .map_err(storage_error)?;
  eukhe_platform::perms::restrict_dir(&dir)
    .map_err(|error| storage_error(StorageError::failed(error)))?;
  let storage = Arc::new(storage);
  Ok(OpenedStorage {
    storage: Arc::clone(&storage) as Arc<dyn Storage>,
    storage_dir: Some(dir),
    jsonl: Some(storage),
    opened_from,
  })
}

struct SessionResources {
  resources: LoadedResources,
  generic_mcp_servers: Vec<String>,
  mcp: Arc<Mutex<crate::providers::mcp::McpManager>>,
  python_skills: Vec<crate::execution::kernel::KernelPythonSkill>,
}

fn load_session_resources(
  config: &SessionConfig,
  manager: &SettingsManager,
) -> (
  Vec<SettingsError>,
  tokio::task::JoinHandle<Result<SessionResources, OpenError>>,
) {
  let (user_servers, mcp_diagnostics) =
    crate::providers::mcp::parse_user_servers(&manager.get_mcp_servers());
  let declares = |document: &crate::resources::settings::Settings, name: &str| {
    document
      .mcp_servers
      .as_ref()
      .is_some_and(|servers| servers.contains_key(name))
  };
  let mcp_errors = mcp_diagnostics
    .into_iter()
    .map(|diagnostic| SettingsError {
      scope: if declares(manager.project_settings(), &diagnostic.name)
        && !declares(manager.global_settings(), &diagnostic.name)
      {
        SettingsScope::Project
      } else {
        SettingsScope::Global
      },
      message: diagnostic.to_string(),
    })
    .collect();
  let cwd = config.cwd.clone();
  let agent_dir = config.agent_dir.clone();
  let prompt = config.prompt.clone();
  let shared_mcp = config.mcp.clone();
  let loading = tokio::task::spawn_blocking(move || {
    let (skill_overrides, persistent_servers, built_mcp) =
      crate::providers::mcp::McpManager::prompt_gating(user_servers, &agent_dir);
    let mut extra_builtin_skill_overrides = prompt.extra_builtin_skill_overrides.clone();
    extra_builtin_skill_overrides.extend(skill_overrides);
    let mut generic_mcp_servers = prompt.generic_mcp_servers.clone();
    for server in persistent_servers {
      if !generic_mcp_servers.contains(&server) {
        generic_mcp_servers.push(server);
      }
    }
    let settings = SettingsManager::create(&cwd, &agent_dir);
    let trust = settings.project_trust().clone();
    let mut resources = load_resources(ResourceLoaderOptions {
      cwd: cwd.clone(),
      agent_dir: agent_dir.clone(),
      settings: Some(settings),
      extra_builtin_skill_overrides,
      additional_skill_paths: prompt.additional_skill_paths.clone(),
      additional_prompt_paths: prompt.additional_prompt_paths.clone(),
      no_skills: prompt.no_skills,
      no_prompt_templates: prompt.no_prompt_templates,
      no_context_files: prompt.no_context_files,
      system_prompt: prompt.custom_system_prompt.clone(),
      append_system_prompt: prompt.append_system_prompt.clone(),
      ..ResourceLoaderOptions::default()
    })
    .map_err(OpenError::Resources)?;
    let kernel_skills = kernel_python_skills(&resources.skills, trust.level);
    let withheld_packages =
      crate::execution::kernel::bootstrap::lock::withheld_project_packages(&trust);
    for message in trust
      .warning(&kernel_skills.withheld)
      .into_iter()
      .chain(withheld_packages)
    {
      resources
        .skill_diagnostics
        .push(crate::resources::skills::ResourceDiagnostic::Warning {
          message,
          path: None,
        });
    }
    let mcp = shared_mcp.unwrap_or_else(|| Arc::new(Mutex::new(built_mcp)));
    Ok(SessionResources {
      resources,
      generic_mcp_servers,
      mcp,
      python_skills: kernel_skills.admitted,
    })
  });
  (mcp_errors, loading)
}

async fn loaded_resources(
  loading: tokio::task::JoinHandle<Result<SessionResources, OpenError>>,
) -> Result<SessionResources, OpenError> {
  loading.await.map_err(|error| {
    OpenError::Resources(anyhow::anyhow!("resource loading task failed: {error}"))
  })?
}

async fn open_root(
  harness: &Harness,
  config: &SessionConfig,
  models: &eukhe_ai::models::Models,
  manager: &SettingsManager,
  reopening: bool,
  cx: &Context,
) -> Result<(Conversation, Option<String>), OpenError> {
  if let Some(root) = harness.conversation(ROOT_CONVERSATION_ID, cx).await? {
    let agent = root.agent(cx).await?;
    if agent.model.is_some() {
      return Ok((root, None));
    }
    let thinking = config.thinking.unwrap_or(agent.thinking_level);
    let opened = resolve_open_model(
      models,
      manager,
      config.model.as_ref(),
      ThinkingRequest::Explicit(thinking),
      cx,
    )
    .await?;
    let notice = opened.notice();
    if let Some(resolved) = opened.resolved {
      root
        .configure(
          AgentChange {
            model: FieldChange::Set(resolved.model),
            thinking_level: FieldChange::Set(resolved.thinking),
            ..AgentChange::default()
          },
          cx,
        )
        .await?;
    }
    return Ok((root, notice));
  }
  if reopening {
    return Err(OpenError::Harness(SessionError::other(
      std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "saved session has no root conversation",
      ),
    )));
  }
  let thinking = config
    .thinking
    .map_or(ThinkingRequest::Default, ThinkingRequest::Explicit);
  let opened = resolve_open_model(models, manager, config.model.as_ref(), thinking, cx).await?;
  let notice = opened.notice();
  let mut agent = AgentChange {
    cwd: FieldChange::Set(config.cwd.to_string_lossy().into_owned()),
    ..AgentChange::default()
  };
  match opened.resolved {
    Some(resolved) => {
      agent.model = FieldChange::Set(resolved.model);
      agent.thinking_level = FieldChange::Set(resolved.thinking);
    }
    None => agent.thinking_level = config.thinking.map_or(FieldChange::Keep, FieldChange::Set),
  }
  let root = harness
    .root(
      RootOptions {
        agent: Some(agent),
        init: None,
      },
      cx,
    )
    .await?;
  Ok((root, notice))
}

/// # Errors
async fn settle_main_agent(
  harness: &Harness,
  main: &Conversation,
  config: &SessionConfig,
  models: &eukhe_ai::models::Models,
  manager: &SettingsManager,
  cx: &Context,
) -> Result<Option<String>, OpenError> {
  let state: Option<AgentState> = harness
    .snapshot(&AGENT_DOC, main.id(), cx)
    .await?
    .map(|value| from_json(&JsonValue::Object(value)))
    .transpose()
    .map_err(SessionError::other)?;
  let stored = state.as_ref().and_then(|state| state.thinking_level);
  let mut change = AgentChange::default();
  let mut notice = None;
  let model = if let Some(model) = state.and_then(|state| state.model) {
    models.get_model(&model.provider, &model.model_id)
  } else {
    match resolve_open_model(
      models,
      manager,
      config.model.as_ref(),
      ThinkingRequest::Default,
      cx,
    )
    .await
    {
      Ok(opened) => {
        notice = opened.notice();
        match opened.resolved {
          Some(resolved) => {
            let model = models.get_model(&resolved.model.provider, &resolved.model.model_id);
            change.model = FieldChange::Set(resolved.model);
            model
          }
          None => None,
        }
      }
      Err(ModelsError::Cancelled) => return Err(ModelsError::Cancelled.into()),
      Err(error) => {
        tracing::warn!(%error, "the session has no model and none resolves");
        None
      }
    }
  };
  let level = stored.unwrap_or_else(|| default_thinking_level(manager));
  let settled = model
    .as_ref()
    .map_or(level, |model| clamp_thinking_level(model, level));
  if stored != Some(settled) {
    change.thinking_level = FieldChange::Set(settled);
  }
  if change.model != FieldChange::Keep || change.thinking_level != FieldChange::Keep {
    main.configure(change, cx).await?;
  }
  Ok(notice)
}

async fn close_after_failure(harness: &Harness, cx: &Context) {
  if let Err(error) = harness.close(cx).await {
    tracing::warn!(error = %error, "closing a session that failed to open");
  }
}

#[must_use]
pub fn session_artifact_dir_for_log(log: &std::path::Path) -> Option<std::path::PathBuf> {
  let id = log.file_stem()?.to_string_lossy().to_string();
  let artifacts_root = log.parent()?.parent()?.join("session-artifacts");
  Some(artifacts_root.join(id))
}

#[cfg(test)]
pub(crate) mod tests;
