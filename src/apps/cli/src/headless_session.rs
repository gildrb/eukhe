use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eukhe_ai::providers::faux_script::{
  create_faux_script_models, parse_faux_script, FauxScriptError,
};
use eukhe_chord::context::Context;
use eukhe_core::storage::history::discovery::SessionSelectorError;
use eukhe_core::{
  session::{
    carried_thinking_level, default_thinking_level, open_session, EukheSession, ModelRequest,
    OpenError, PromptConfig, SessionConfig, SessionRole, SessionStorage, ThinkingRequest,
  },
  storage::{
    fork_session, most_recent_session_for_cwd, read_session_cwd, resolve_session, ForkError,
    ForkPoint, ImportError, ResolvedListing, SessionLocation,
  },
};
use eukhe_daemon::hold_refusal::{refusal_message, HoldIdentity};
use eukhe_daemon::job_notices::HeadlessWakes;
use eukhe_daemon::lease::{SessionAlreadyActiveError, SessionLease};
use eukhe_daemon::rpc::session::RpcEngineRequest;
use eukhe_durable::harness::types::{AgentChange, FieldChange};
use eukhe_durable::session::SessionError;
use eukhe_tui::session_open_error::{already_active_error, SessionHolder};
use eukhe_types::effects::RunReport;

use crate::mode::{AppMode, RunOptions};

#[derive(Debug, thiserror::Error)]
pub(crate) enum HeadlessSessionError {
  #[error(
        "{}.{}\nOpen eukhe and press left-arrow to browse sessions.",
        .0.message(),
        .0.suggestion().unwrap_or_default()
    )]
  Selector(#[source] SessionSelectorError),
  #[error("{0}")]
  AbsolutePath(#[source] std::io::Error),
  #[error("Cannot fork: source session file is not a regular file: {}", .0.display())]
  ForkSourceNotRegular(PathBuf),
  #[error("Cannot fork: source session file is empty or invalid: {}", .0.display())]
  ForkSourceInvalid(PathBuf),
  #[error("{0:#}")]
  Fork(#[source] ForkError),
  #[error("could not lease the fresh session {}: {source:#}", .dir.display())]
  FreshLease {
    dir: PathBuf,
    #[source]
    source: anyhow::Error,
  },
  #[error("failed to import legacy session {}: {source}", .file.display())]
  ImportLegacy {
    file: PathBuf,
    #[source]
    source: ImportError,
  },
  #[error("{0:#}")]
  Open(#[source] OpenError),
  #[error("invalid EUKHE_FAUX_SCRIPT: {0}")]
  FauxScript(#[source] FauxScriptError),
  #[error("cannot open the chat memory: {0:#}")]
  ChatMemory(#[source] anyhow::Error),
  #[error("MCP manager construction failed: {0}")]
  McpManager(#[source] tokio::task::JoinError),
  #[error("cannot set the session's budget: {0}")]
  Budget(#[source] eukhe_core::budget::RunError),
  #[error("cannot set the session's budget: {0}")]
  BudgetTask(#[source] tokio::task::JoinError),
  #[error("{0:#}")]
  Agent(#[source] SessionError),
  #[error("{0:#}")]
  Model(#[source] eukhe_core::session::ModelsError),
  #[error("Could not check active sessions: {0:#}")]
  ActiveSessionsCheck(#[source] anyhow::Error),
  #[error("{}", already_active_error(.holder, .session_path))]
  HeldByDaemonSession {
    holder: SessionHolder,
    session_path: PathBuf,
  },
  #[error("Session is already active in {active_session_id}: {}", .session_path.display())]
  ListedActive {
    active_session_id: String,
    session_path: PathBuf,
  },
  #[error("{}", hold_refusal(.source, .session_path))]
  Held {
    #[source]
    source: SessionAlreadyActiveError,
    session_path: PathBuf,
  },
  #[error("could not verify the session file is not held: {0:#}")]
  LeaseCheck(#[source] anyhow::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResumeNotice {
  Forked {
    selector: String,
    project: String,
    session_id: String,
  },
  Relocated {
    stored: PathBuf,
    cwd: PathBuf,
  },
}

impl std::fmt::Display for ResumeNotice {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Forked {
        selector,
        project,
        session_id,
      } => write!(
        formatter,
        "session {selector} belongs to another project ({project}); forked it into this project as session {session_id}"
      ),
      Self::Relocated { stored, cwd } => write!(
        formatter,
        "the session's working directory {} no longer exists; the session continues in {}",
        stored.display(),
        cwd.display()
      ),
    }
  }
}

fn hold_refusal(active: &SessionAlreadyActiveError, session_path: &Path) -> String {
  refusal_message(
    &HoldIdentity {
      pid: active.holder_pid,
      active_session_id: active.active_session_id.clone(),
    },
    Some(session_path),
  )
}

pub(crate) struct HeadlessSession {
  pub session: Arc<EukheSession>,
  pub lease: Option<SessionLease>,
  pub session_id: String,
  pub cwd: PathBuf,
  pub parent_session: Option<PathBuf>,
  pub notice: Option<ResumeNotice>,
  pub wakes: HeadlessWakes,
  pub reports: RunReports,
}

pub(crate) fn sessions_dir(options: &RunOptions) -> Cow<'_, Path> {
  options.session.session_dir.as_deref().map_or_else(
    || Cow::Owned(options.config.agent_dir.join("sessions")),
    Cow::Borrowed,
  )
}

pub(crate) enum Selection {
  Memory,
  Fresh {
    cwd: PathBuf,
  },
  Open {
    location: SessionLocation,
    reuse_lease: bool,
    cwd_override: Option<PathBuf>,
  },
  Fork {
    source: SessionLocation,
    other_project: Option<OtherProject>,
  },
}

pub(crate) struct OtherProject {
  selector: String,
  project: String,
}

impl OtherProject {
  pub(crate) fn forked_as(self, session_id: String) -> ResumeNotice {
    ResumeNotice::Forked {
      selector: self.selector,
      project: self.project,
      session_id,
    }
  }
}

pub(crate) struct SessionCwd {
  pub cwd: PathBuf,
  pub notice: Option<ResumeNotice>,
}

/// # Errors
pub(crate) async fn open_headless_session(
  options: &RunOptions,
  target: RpcEngineRequest,
  cx: &Context,
) -> Result<HeadlessSession, HeadlessSessionError> {
  let config = &options.config;
  let (selection, budget) = match target {
    RpcEngineRequest::Startup => (select(options, cx).await?, config.budget),
    RpcEngineRequest::New { cwd } => (
      Selection::Fresh {
        cwd: cwd.unwrap_or_else(|| config.cwd.clone()),
      },
      config.budget,
    ),
    RpcEngineRequest::Open {
      session_path,
      reuse_lease,
    } => (
      Selection::Open {
        location: SessionLocation::from_path(session_path),
        reuse_lease,
        cwd_override: None,
      },
      None,
    ),
  };
  let opened = match selection {
    Selection::Memory => {
      open(
        options,
        config.cwd.clone(),
        new_session_id(),
        SessionStorage::Memory,
        /*lease*/ None,
        cx,
      )
      .await?
    }
    Selection::Fresh { cwd } => {
      let session_id = new_session_id();
      let dir = sessions_dir(options).join(&session_id);
      let lease = lease_fresh(&dir, &config.agent_dir)?;
      open(options, cwd, session_id, jsonl(dir), Some(lease), cx).await?
    }
    Selection::Fork {
      source,
      other_project,
    } => {
      let cwd = config.cwd.clone();
      let (session_id, dir, lease) = fork_into_fresh(options, &source, &cwd, cx).await?;
      let mut opened = open(options, cwd, session_id, jsonl(dir), Some(lease), cx).await?;
      apply_flag_model(options, &opened.session, cx).await?;
      opened.parent_session = Some(source.path().to_path_buf());
      opened.notice = other_project.map(|other| other.forked_as(opened.session_id.clone()));
      opened
    }
    Selection::Open {
      location,
      reuse_lease,
      cwd_override,
    } => {
      let dir = location.storage_dir();
      let session_id = dir
        .file_name()
        .map_or_default(|name| name.to_string_lossy().into_owned());
      let SessionCwd { cwd, notice } =
        stored_cwd(&location, &config.cwd, cwd_override.as_deref(), cx).await;
      let lease = if reuse_lease {
        None
      } else {
        Some(session_open_guard(options.daemon_socket.as_deref(), &dir).await?)
      };
      if let SessionLocation::Legacy(file) = &location {
        if !dir.exists() {
          eukhe_core::storage::import_legacy_session(file, &dir, cx)
            .await
            .map_err(|source| HeadlessSessionError::ImportLegacy {
              file: file.clone(),
              source,
            })?;
        }
      }
      let mut opened = open(options, cwd, session_id, jsonl(dir), lease, cx).await?;
      if cwd_override.is_some() || notice.is_some() {
        set_main_cwd(&opened.session, &opened.cwd, cx).await?;
      }
      apply_flag_model(options, &opened.session, cx).await?;
      opened.notice = notice;
      opened
    }
  };
  if let Some(limits) = budget {
    let gate = opened.session.budget();
    tokio::task::spawn_blocking(move || gate.set_standing(limits))
      .await
      .map_err(HeadlessSessionError::BudgetTask)?
      .map_err(HeadlessSessionError::Budget)?;
  }
  if let Some(notice) = &opened.notice {
    eprintln!("eukhe: {notice}");
  }
  Ok(opened)
}

/// # Errors
pub(crate) async fn fork_into_fresh(
  options: &RunOptions,
  source: &SessionLocation,
  cwd: &Path,
  cx: &Context,
) -> Result<(String, PathBuf, SessionLease), HeadlessSessionError> {
  if let SessionLocation::Legacy(file) = source {
    let non_regular = tokio::fs::metadata(file)
      .await
      .is_ok_and(|metadata| !metadata.is_file());
    if non_regular {
      return Err(HeadlessSessionError::ForkSourceNotRegular(file.clone()));
    }
    if eukhe_core::storage::history::manager::read_session_header(file).is_none() {
      return Err(HeadlessSessionError::ForkSourceInvalid(file.clone()));
    }
  }
  let session_id = new_session_id();
  let dir = sessions_dir(options).join(&session_id);
  let lease = lease_fresh(&dir, &options.config.agent_dir)?;
  fork_session(source, ForkPoint::Latest, Some(cwd), &dir, cx)
    .await
    .map_err(HeadlessSessionError::Fork)?;
  Ok((session_id, dir, lease))
}

/// # Errors
pub(crate) async fn resolve_fork_source(
  options: &RunOptions,
  selector: &str,
  cx: &Context,
) -> Result<SessionLocation, HeadlessSessionError> {
  let expanded = crate::config::expand_tilde_path(selector);
  let selector = expanded.to_string_lossy();
  let resolved = resolve_session(&selector, &options.config.cwd, &sessions_dir(options), cx)
    .await
    .map_err(HeadlessSessionError::Selector)?;
  Ok(match resolved {
    ResolvedListing::Path(location) => location,
    ResolvedListing::Local(listing) | ResolvedListing::Global(listing) => listing.location,
  })
}

/// # Errors
pub(crate) async fn select(
  options: &RunOptions,
  cx: &Context,
) -> Result<Selection, HeadlessSessionError> {
  if options.session.no_session {
    return Ok(Selection::Memory);
  }
  let cwd = &options.config.cwd;
  if let Some(selector) = &options.session.fork {
    let source = resolve_fork_source(options, selector, cx).await?;
    return Ok(Selection::Fork {
      source,
      other_project: None,
    });
  }
  let sessions_dir = sessions_dir(options);
  let reopen = |location| {
    Ok(Selection::Open {
      location: absolute_location(location)?,
      reuse_lease: false,
      cwd_override: options.session.cwd_from_flag.then(|| cwd.clone()),
    })
  };
  if let crate::args::Resume::Selector(selector) = &options.session.resume {
    let resolved = resolve_session(selector, cwd, &sessions_dir, cx)
      .await
      .map_err(HeadlessSessionError::Selector)?;
    return match resolved {
      ResolvedListing::Path(location) => reopen(location),
      ResolvedListing::Local(listing) => reopen(listing.location),
      ResolvedListing::Global(listing) => Ok(Selection::Fork {
        source: listing.location,
        other_project: Some(OtherProject {
          selector: selector.clone(),
          project: listing.cwd,
        }),
      }),
    };
  }
  if options.session.continue_recent {
    if let Some(listing) = most_recent_session_for_cwd(&sessions_dir, cwd, cx).await {
      return reopen(listing.location);
    }
  }
  Ok(Selection::Fresh { cwd: cwd.clone() })
}

fn absolute_location(location: SessionLocation) -> Result<SessionLocation, HeadlessSessionError> {
  let absolute =
    |path: PathBuf| std::path::absolute(path).map_err(HeadlessSessionError::AbsolutePath);
  Ok(match location {
    SessionLocation::Durable(dir) => SessionLocation::Durable(absolute(dir)?),
    SessionLocation::Legacy(file) => SessionLocation::Legacy(absolute(file)?),
  })
}

pub(crate) async fn stored_cwd(
  location: &SessionLocation,
  fallback_cwd: &Path,
  explicit_cwd_override: Option<&Path>,
  cx: &Context,
) -> SessionCwd {
  let session_cwd = if let Some(cwd) = explicit_cwd_override {
    cwd.to_path_buf()
  } else {
    read_session_cwd(location, cx)
      .await
      .filter(|cwd| !cwd.is_empty())
      .map_or_else(|| fallback_cwd.to_path_buf(), PathBuf::from)
  };
  if session_cwd.exists() {
    return SessionCwd {
      cwd: session_cwd,
      notice: None,
    };
  }
  SessionCwd {
    cwd: fallback_cwd.to_path_buf(),
    notice: Some(ResumeNotice::Relocated {
      stored: session_cwd,
      cwd: fallback_cwd.to_path_buf(),
    }),
  }
}

fn new_session_id() -> String {
  uuid::Uuid::now_v7().to_string()
}

fn jsonl(dir: PathBuf) -> SessionStorage {
  SessionStorage::Jsonl { dir, fsync: true }
}

#[derive(Clone, Default)]
pub(crate) struct RunReports(Arc<std::sync::Mutex<Vec<RunReport>>>);

impl RunReports {
  fn wire(&self, config: &mut SessionConfig) {
    let kept = self.clone();
    config.run_report = Some(Arc::new(move |report| kept.lock().push(report)));
  }

  pub(crate) fn take(&self) -> Vec<RunReport> {
    std::mem::take(&mut *self.lock())
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, Vec<RunReport>> {
    self
      .0
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
  }
}

async fn open(
  options: &RunOptions,
  cwd: PathBuf,
  session_id: String,
  storage: SessionStorage,
  lease: Option<SessionLease>,
  cx: &Context,
) -> Result<HeadlessSession, HeadlessSessionError> {
  let mut config = session_config(options, &cwd, &session_id, storage).await?;
  let session_file = match &config.storage {
    SessionStorage::Jsonl { dir, .. } => Some(dir.as_path()),
    SessionStorage::Memory => None,
  };
  let children = crate::headless_children::HeadlessChildren::new(
    options,
    &session_id,
    &cwd,
    session_file,
    config.role.rlm_depth,
    config.role.rlm_max_depth,
  );
  config.children = Some(children.host());
  children.register_agent_messaging(&mut config);
  let wakes = HeadlessWakes::default();
  wakes.wire(&mut config);
  let reports = RunReports::default();
  reports.wire(&mut config);
  let session = open_session(config, cx)
    .await
    .map(Arc::new)
    .map_err(HeadlessSessionError::Open)?;
  wakes.bind(&session);
  children.bind(&session);
  Ok(HeadlessSession {
    session,
    lease,
    session_id,
    cwd,
    parent_session: None,
    notice: None,
    wakes,
    reports,
  })
}

const HEADLESS_GUIDELINE: &str = "This run is headless (`eukhe -p`): nobody answers a question before it ends, and its exit code says whether the task is done. Work the whole task through before your final answer: make a reasonable assumption where you would ask, and treat a failed command as something to fix, not a reason to stop. Your final answer is the run's report: say what you did and how you checked it, and list plainly any part that is not done and why. A run whose final answer lists work left exits 1 and prints what remains.";

fn headless_guidelines(mode: AppMode) -> Vec<String> {
  match mode {
    AppMode::Print | AppMode::Json => vec![HEADLESS_GUIDELINE.to_owned()],
    AppMode::Rpc | AppMode::Acp | AppMode::Interactive | AppMode::Daemon => Vec::new(),
  }
}

async fn session_config(
  options: &RunOptions,
  cwd: &Path,
  session_id: &str,
  storage: SessionStorage,
) -> Result<SessionConfig, HeadlessSessionError> {
  let config = &options.config;
  let mut session = SessionConfig::new(&config.agent_dir, cwd, session_id, storage);
  session.role = SessionRole {
    rlm_depth: 0,
    rlm_max_depth: eukhe_daemon::rlm_children::DEFAULT_RLM_MAX_DEPTH,
    parent: None,
    worker: false,
    tree: None,
  };
  session.thinking = config.thinking;
  session.host = options.app_mode.session_host();
  session.run_kind = eukhe_types::budget::RunKind::Headless;
  session.prompt = PromptConfig {
    custom_system_prompt: config.system_prompt.clone(),
    append_system_prompt: config.append_system_prompt.clone(),
    additional_skill_paths: config
      .skills
      .iter()
      .map(|path| path.display().to_string())
      .collect(),
    additional_prompt_paths: config
      .prompt_templates
      .iter()
      .map(|path| path.display().to_string())
      .collect(),
    no_skills: config.no_skills,
    no_prompt_templates: config.no_prompt_templates,
    no_context_files: config.no_context_files,
    guidelines: headless_guidelines(options.app_mode),
    ..PromptConfig::default()
  };
  if let Ok(script) = std::env::var("EUKHE_FAUX_SCRIPT") {
    let script = parse_faux_script(&script).map_err(HeadlessSessionError::FauxScript)?;
    session.model = Some(ModelRequest {
      provider: Some("faux".to_owned()),
      pattern: script.model.id.to_string(),
    });
    let (models, _provider) = create_faux_script_models(script);
    session.models = Some(models);
  } else {
    session.model = flag_model(options);
    let chat_memory =
      eukhe_core::resources::settings::SettingsManager::create(cwd, &config.agent_dir)
        .get_memory_chat();
    if chat_memory {
      let memory = eukhe_core::session::memory::Memory::open(
        eukhe_core::session::memory::session_chat_dir(&config.agent_dir, session_id),
        Arc::new(
          eukhe_core::session::memory::SettingsSummarizer::in_process(config.agent_dir.clone())
            .for_session(session_id),
        ),
      )
      .await
      .map_err(HeadlessSessionError::ChatMemory)?;
      session.memory = Some(memory);
    }
    let (cwd, agent_dir) = (cwd.to_path_buf(), config.agent_dir.clone());
    let manager =
      tokio::task::spawn_blocking(move || crate::mcp_login::cli_mcp_manager(&cwd, &agent_dir))
        .await
        .map_err(HeadlessSessionError::McpManager)?;
    session.mcp = Some(Arc::new(std::sync::Mutex::new(manager)));
  }
  Ok(session)
}

fn flag_model(options: &RunOptions) -> Option<ModelRequest> {
  options.config.model.as_ref().map(|pattern| ModelRequest {
    provider: options.config.provider.clone(),
    pattern: pattern.clone(),
  })
}

async fn apply_flag_model(
  options: &RunOptions,
  session: &EukheSession,
  cx: &Context,
) -> Result<(), HeadlessSessionError> {
  let main = session.main();
  let agent = main.agent(cx).await.map_err(HeadlessSessionError::Agent)?;
  let flagged = options.config.model.is_some() || options.config.thinking.is_some();
  if !flagged && agent.model.is_some() {
    return Ok(());
  }
  let deps = session.deps();
  let settings = deps.settings.manager();
  let thinking = match (options.config.thinking, &agent.model) {
    (Some(level), _) => ThinkingRequest::Explicit(level),
    (None, Some(current)) => ThinkingRequest::Carried(carried_thinking_level(
      deps
        .models
        .get_model(&current.provider, &current.model_id)
        .as_ref(),
      agent.thinking_level,
      || default_thinking_level(&settings),
    )),
    (None, None) => ThinkingRequest::Default,
  };
  let requested = match agent.model {
    Some(model) if options.config.model.is_none() => Some(ModelRequest::from(model)),
    _ => std::env::var("EUKHE_FAUX_SCRIPT").map_or_else(
      |_| flag_model(options),
      |script| {
        parse_faux_script(&script).ok().map(|script| ModelRequest {
          provider: Some("faux".to_owned()),
          pattern: script.model.id.to_string(),
        })
      },
    ),
  };
  let resolved = eukhe_core::session::resolve_session_model(
    &deps.models,
    &settings,
    requested.as_ref(),
    thinking,
    cx,
  )
  .await
  .map_err(HeadlessSessionError::Model)?;
  let Some(resolved) = resolved else {
    return Ok(());
  };
  main
    .configure(
      AgentChange {
        model: FieldChange::Set(resolved.model),
        thinking_level: FieldChange::Set(resolved.thinking),
        ..AgentChange::default()
      },
      cx,
    )
    .await
    .map_err(HeadlessSessionError::Agent)
}

async fn set_main_cwd(
  session: &EukheSession,
  cwd: &Path,
  cx: &Context,
) -> Result<(), HeadlessSessionError> {
  session
    .main()
    .configure(
      AgentChange {
        cwd: FieldChange::Set(cwd.to_string_lossy().into_owned()),
        ..AgentChange::default()
      },
      cx,
    )
    .await
    .map_err(HeadlessSessionError::Agent)
}

fn lease_fresh(dir: &Path, agent_dir: &Path) -> Result<SessionLease, HeadlessSessionError> {
  eukhe_daemon::lease::acquire_runtime_session_lease(dir, agent_dir).map_err(|source| {
    HeadlessSessionError::FreshLease {
      dir: dir.to_path_buf(),
      source,
    }
  })
}

pub(crate) async fn session_open_guard(
  socket_path: Option<&str>,
  session_path: &Path,
) -> Result<SessionLease, HeadlessSessionError> {
  let socket = crate::interactive_mode::resolve_socket_path(socket_path);
  let connection = match eukhe_client::daemon_client::DaemonClient::connect_probe(
    &socket,
    crate::daemon_command::HELLO_TIMEOUT_MS,
  )
  .await
  {
    Ok(connection) => Some(connection),
    Err(error) if eukhe_client::daemon_client::is_connect_failure(&error) => None,
    Err(error) => {
      return Err(HeadlessSessionError::ActiveSessionsCheck(
        crate::daemon_command::connect_error(error, &socket),
      ));
    }
  };
  if let Some((client, mut events)) = connection {
    let list = eukhe_types::daemon::DaemonCommand::List {
      id: None,
      all: None,
      cwd: None,
      session_dir: None,
      include_client_owned: None,
      rest: serde_json::Map::default(),
    };
    let list = crate::daemon_command::request(
      &client,
      &mut events,
      list,
      eukhe_client::daemon_client::DEFAULT_REQUEST_TIMEOUT_MS,
    )
    .await
    .map_err(HeadlessSessionError::ActiveSessionsCheck)?;
    if list.success {
      let target = eukhe_daemon::lease::canonical_session_path(session_path);
      let held_row = list
        .data
        .as_ref()
        .and_then(|data| data.get("sessions"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .find(|row| {
          row
            .get("sessionFile")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|file| {
              eukhe_daemon::lease::canonical_session_path(Path::new(file)) == target
            })
        });
      if let Some(row) = held_row {
        let active_session_id = row
          .get("activeSessionId")
          .or_else(|| row.get("id"))
          .and_then(serde_json::Value::as_str)
          .unwrap_or_default();
        return Err(
          if let Some(holder) =
            eukhe_tui::session_open_error::holder_from_roster(std::slice::from_ref(row), &target)
          {
            HeadlessSessionError::HeldByDaemonSession {
              holder,
              session_path: target,
            }
          } else {
            HeadlessSessionError::ListedActive {
              active_session_id: active_session_id.to_owned(),
              session_path: target,
            }
          },
        );
      }
    }
  }
  let agent_dir = crate::config::get_agent_dir();
  eukhe_daemon::lease::acquire_runtime_session_lease(session_path, &agent_dir).map_err(|error| {
    error.downcast::<SessionAlreadyActiveError>().map_or_else(
      HeadlessSessionError::LeaseCheck,
      |source| HeadlessSessionError::Held {
        source,
        session_path: session_path.to_path_buf(),
      },
    )
  })
}

#[cfg(test)]
mod tests;
