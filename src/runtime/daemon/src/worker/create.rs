use super::session_core::RuntimeKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eukhe_ai::providers::faux_script::FauxScriptError;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_core::acceptance::seed_acceptance;
use eukhe_core::orchestration::autonomous::config::AgentAutonomousConfig;
use eukhe_core::orchestration::autonomous::{autonomous_state, configure_autonomous};
use eukhe_core::session::cvar_agent::CvarAgent;
use eukhe_core::session::{
  ModelRequest, ParentLink, PromptConfig, SessionConfig, SessionRole, SessionStorage,
};
use eukhe_core::storage::{RecoveredSession, SessionLocation};
use eukhe_durable::harness::types::{AgentChange, FieldChange};
use eukhe_types::acceptance::AcceptanceSeed;
use eukhe_types::daemon::agent_tree::TreePlace;
use eukhe_types::daemon::SessionEvent;
use eukhe_types::pi_ai::ModelThinkingLevel;
use serde::Deserialize;
use serde_json::{json, Value};

use super::budget::{apply_create_budget, CreateBudget};
use super::durable_host::{self, meta, HostRequest, HostedSession};
use super::{emit_event_locked, lock_core, paths, Worker};
use crate::protocol::CommandFailure;

#[derive(Debug, thiserror::Error)]
pub(crate) enum CreatePayloadError {
  #[error("{source}")]
  ExpandTilde {
    #[source]
    source: anyhow::Error,
  },
  #[error("{source}")]
  SessionsDir {
    #[source]
    source: anyhow::Error,
  },
  #[error("Session cannot be both no-session and session-pathed")]
  NoSessionWithPath,
  #[error("Invalid sessionId: expected a single file name. Use sessionPath to open a path.")]
  InvalidSessionId,
  #[error(
    "Invalid thinking level \"{level}\". Valid values: off, minimal, low, medium, high, xhigh, max"
  )]
  ThinkingLevel { level: String },
  #[error("Invalid thinking level: expected a string")]
  ThinkingNotString,
  #[error("create {key} must be a non-negative integer")]
  RlmDepth { key: &'static str },
  #[error(transparent)]
  Cwd(#[from] crate::workspace::session_cwd::CwdError),
  #[error("Invalid {key}: {source}")]
  Field {
    key: &'static str,
    #[source]
    source: serde_json::Error,
  },
}

pub(crate) struct CreateParams {
  pub(crate) session_path: Option<PathBuf>,
  pub(crate) no_session: bool,
  pub(crate) name: Option<String>,
  pub(crate) model: Option<ModelRequest>,
  pub(crate) thinking: Option<ModelThinkingLevel>,
  pub(crate) cwd: String,
  pub(crate) session_dir: PathBuf,
  pub(crate) session_id: Option<String>,
  pub(crate) rlm_depth: Option<u32>,
  pub(crate) rlm_max_depth: Option<u32>,
  pub(crate) rlm_child_id: Option<String>,
  pub(crate) worker: bool,
  pub(crate) parent_active_session_id: Option<String>,
  pub(crate) parent_session_id: Option<String>,
  pub(crate) parent_session_path: Option<String>,
  pub(crate) tree: Option<TreePlace>,
  pub(crate) child_script: Option<String>,
  pub(crate) model_patterns: Option<Vec<String>>,
  pub(crate) spawned_by_request_id: Option<String>,
  pub(crate) prompt: PromptConfig,
  pub(crate) autonomous: Option<AgentAutonomousConfig>,
  pub(crate) acceptance: Option<AcceptanceSeed>,
  pub(crate) cvar_family: Option<Vec<eukhe_core::resources::settings::cvar::AgentLayer>>,
  pub(crate) budget: CreateBudget,
  pub(crate) stored_work: eukhe_core::session::StoredWork,
}

impl CreateParams {
  /// # Errors
  pub(crate) fn parse(payload: &Value, agent_dir: &Path) -> Result<Self, CreatePayloadError> {
    let expand = |path: &str| {
      paths::expand_tilde(path).map_err(|source| CreatePayloadError::ExpandTilde { source })
    };
    let session_path = payload
      .get("sessionPath")
      .and_then(Value::as_str)
      .map(expand)
      .transpose()?;
    let no_session = payload
      .get("noSession")
      .and_then(Value::as_bool)
      .unwrap_or(false);
    if session_path.is_some() && no_session {
      return Err(CreatePayloadError::NoSessionWithPath);
    }
    let session_id = payload
      .get("sessionId")
      .and_then(Value::as_str)
      .filter(|id| !id.is_empty());
    if !no_session
      && session_path.is_none()
      && session_id.is_some_and(|id| !eukhe_types::session::is_valid_session_id(id))
    {
      return Err(CreatePayloadError::InvalidSessionId);
    }
    let thinking =
      match payload.get("thinking") {
        None | Some(Value::Null) => None,
        Some(Value::String(level)) => Some(ModelThinkingLevel::parse(level).ok_or_else(|| {
          CreatePayloadError::ThinkingLevel {
            level: level.clone(),
          }
        })?),
        Some(_) => return Err(CreatePayloadError::ThinkingNotString),
      };
    let model = payload
      .get("model")
      .and_then(Value::as_str)
      .map(|pattern| ModelRequest {
        provider: payload
          .get("provider")
          .and_then(Value::as_str)
          .map(str::to_string),
        pattern: pattern.to_string(),
      });
    let session_dir = if let Some(dir) = payload.get("sessionDir").and_then(Value::as_str) {
      expand(dir)?
    } else {
      paths::sessions_dir(agent_dir).map_err(|source| CreatePayloadError::SessionsDir { source })?
    };
    let session_dir =
      std::path::absolute(session_dir).map_err(|source| CreatePayloadError::SessionsDir {
        source: source.into(),
      })?;
    let (rlm_depth, rlm_max_depth) = create_payload_rlm_depth(payload)?;
    let cwd =
      crate::workspace::session_cwd::session_cwd(payload.get("cwd").and_then(Value::as_str))?
        .to_string_lossy()
        .into_owned();
    let metadata = payload
      .get("runtimeMetadata")
      .filter(|metadata| metadata.get("kind").and_then(Value::as_str) == Some("subagent"));
    let text = |value: Option<&Value>, key: &str| {
      value
        .and_then(|value| value.get(key))
        .and_then(Value::as_str)
        .map(str::to_string)
    };
    let custom_system_prompt = field(payload, "systemPrompt")?;
    let append_system_prompt = field(payload, "appendSystemPrompt")?.unwrap_or_default();
    let prompt = PromptConfig {
      custom_system_prompt,
      append_system_prompt,
      additional_skill_paths: field(payload, "skills")?.unwrap_or_default(),
      additional_prompt_paths: field(payload, "promptTemplates")?.unwrap_or_default(),
      ..PromptConfig::default()
    };
    let autonomous = field(payload, "autonomous")?;
    let acceptance = field(payload, "acceptance")?;
    let cvar_family = field(payload, "cvarFamily")?;
    let budget = field(payload, "budget")?.map_or(CreateBudget::Keep, CreateBudget::Set);
    Ok(Self {
      session_path,
      no_session,
      name: text(Some(payload), "name").filter(|name| !name.trim().is_empty()),
      model,
      thinking,
      cwd,
      session_dir,
      session_id: session_id.map(str::to_owned),
      rlm_depth,
      rlm_max_depth,
      rlm_child_id: text(metadata, "rlmChildId"),
      worker: metadata
        .and_then(|metadata| metadata.get("worker"))
        .and_then(Value::as_bool)
        .unwrap_or(false),
      parent_active_session_id: text(metadata, "parentActiveSessionId"),
      parent_session_id: text(metadata, "parentSessionId"),
      parent_session_path: text(Some(payload), "parentSessionPath"),
      tree: metadata.and_then(|metadata| TreePlace::deserialize(metadata).ok()),
      child_script: text(Some(payload), "childScript"),
      model_patterns: payload
        .get("models")
        .and_then(Value::as_array)
        .map(|patterns| {
          patterns
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
        }),
      spawned_by_request_id: text(Some(payload), "spawnedByRequestId"),
      prompt,
      autonomous,
      acceptance,
      cvar_family,
      budget,
      stored_work: if payload.get("interruptedRun").is_some() {
        eukhe_core::session::StoredWork::Stop
      } else {
        eukhe_core::session::StoredWork::Resume
      },
    })
  }

  fn storage(&self) -> (String, SessionStorage) {
    if self.no_session {
      let id = self.session_id.clone().unwrap_or_else(new_session_id);
      return (id, SessionStorage::Memory);
    }
    if let Some(path) = &self.session_path {
      let location = SessionLocation::from_path(path.clone());
      return (
        location.session_id(),
        SessionStorage::Saved {
          location,
          fsync: true,
        },
      );
    }
    let session_id = self.session_id.clone().unwrap_or_else(new_session_id);
    let dir = self.session_dir.join(&session_id);
    (session_id, SessionStorage::Jsonl { dir, fsync: true })
  }

  /// # Errors
  pub(crate) async fn fill_stored_lineage(&mut self, cx: &Context) -> anyhow::Result<()> {
    if self.no_session || self.parent_session_path.is_some() {
      return Ok(());
    }
    let location = if let Some(path) = &self.session_path {
      SessionLocation::from_path(path.clone())
    } else if let Some(id) = &self.session_id {
      SessionLocation::Durable(self.session_dir.join(id))
    } else {
      return Ok(());
    };
    let lineage = match location.saved()? {
      Some(SessionLocation::Durable(dir)) => {
        crate::session_store::read_durable_lineage(&dir, cx).await
      }
      Some(SessionLocation::Legacy(file)) => {
        tokio::task::spawn_blocking(move || legacy_lineage(&file))
          .await?
          .map(|(parent_session_path, rlm_depth)| meta::Lineage {
            parent_session_path,
            parent_session_id: None,
            parent_active_session_id: None,
            rlm_depth,
            worker: false,
          })
      }
      None => None,
    };
    if let Some(lineage) = lineage {
      self.parent_session_path = Some(lineage.parent_session_path);
      if self.parent_session_id.is_none() {
        self.parent_session_id = lineage.parent_session_id;
      }
      if self.parent_active_session_id.is_none() {
        self.parent_active_session_id = lineage.parent_active_session_id;
      }
      if self.rlm_depth.is_none() {
        self.rlm_depth = Some(lineage.rlm_depth);
      }
      self.worker |= lineage.worker;
    }
    Ok(())
  }
}

fn new_session_id() -> String {
  uuid::Uuid::now_v7().to_string()
}

fn legacy_lineage(legacy: &Path) -> Option<(String, u32)> {
  let header = eukhe_core::storage::history::manager::read_session_header(legacy)?;
  let parent = header.parent_session?;
  let depth = header
    .rlm_depth
    .and_then(|depth| u32::try_from(depth).ok())
    .unwrap_or(1);
  Some((crate::session_store::storage_session_path(&parent), depth))
}

impl Worker {
  pub(super) async fn handle_create(&self, payload: &Value) -> Result<Value, CommandFailure> {
    let _create_gate = self.create_gate.lock().await;
    let existing_summary = {
      let core = lock_core(&self.core);
      core.created.then(|| self.summary_snapshot_locked(&core))
    };
    if let Some(summary) = existing_summary {
      let summary = summary.finish();
      self.rebind_herdr_reporter(payload);
      let applied = match (
        CreateParams::parse(payload, &self.config.agent_dir),
        self.session.get(),
      ) {
        (Ok(params), Some(hosted)) => apply_create_budget(&hosted, &params.budget).await,
        (Ok(_), None) => Ok(()),
        (Err(error), _) => Err(error.to_string()),
      };
      applied.map_err(|error| {
        CommandFailure::plain(format!("the session's budget was not set: {error}"))
      })?;
      return Ok(serde_json::to_value(&summary).unwrap_or(Value::Null));
    }
    let mut params = CreateParams::parse(payload, &self.config.agent_dir)
      .map_err(|error| CommandFailure::plain(error.to_string()))?;
    let cx = BACKGROUND_CONTEXT.clone();
    params.fill_stored_lineage(&cx).await?;
    let hosted = self.open_hosted(&params, &cx).await?;
    self.install_hosted(hosted, &params, &cx).await?;
    self.rebind_herdr_reporter(payload);
    self.bind_scheduled_jobs().await?;
    let summary = {
      let core = lock_core(&self.core);
      self.summary_snapshot_locked(&core)
    }
    .finish();
    self
      .record_recovery(true, "create")
      .map_err(|error| CommandFailure::plain(format!("record create recovery: {error:#}")))?;
    if let Some(registration) = &self.registration {
      registration.notify_session_created(summary.session_id.clone());
    }
    self.poke_context_tree_refresh();
    let mut data = serde_json::to_value(&summary).unwrap_or(Value::Null);
    if payload.get("interruptedCompaction").is_some() {
      let persisted = match self.abort_interrupted_compaction(&cx).await {
        Ok(()) => true,
        Err(error) => {
          eprintln!(
            "eukhe-daemon worker: landing the interrupted compaction's abort failed: {error:#}"
          );
          false
        }
      };
      data["interruptedCompactionPersisted"] = json!(persisted);
    }
    if let Some(interrupted) = payload.get("interruptedRun") {
      match self.resume_interrupted_run(interrupted, &cx).await {
        Ok(next) => {
          data["interruptedRunPersisted"] = json!(true);
          data["interruptedRunEnded"] = json!(matches!(
            next,
            eukhe_bend::rules::restart_turn::Reopened::End { .. }
          ));
        }
        Err(error) => {
          eprintln!(
            "eukhe-daemon worker: the turn the supervisor interrupted did not go on: {error:#}"
          );
          data["interruptedRunPersisted"] = json!(false);
        }
      }
    }
    Ok(data)
  }

  async fn abort_interrupted_compaction(&self, cx: &Context) -> anyhow::Result<()> {
    let Some(hosted) = self.session.get() else {
      return Err(::core::convert::Into::into(anyhow::anyhow!(
        "the created session is not installed"
      )));
    };
    let main = hosted.main()?;
    let aborted =
      crate::compaction::durable::abort_compactions(hosted.harness(), &main, cx).await?;
    for task in aborted {
      hosted.harness().wait_for_task(task, cx).await?;
    }
    hosted.deps().observers_settled().await;
    Ok(())
  }

  async fn resume_interrupted_run(
    &self,
    interrupted: &Value,
    cx: &Context,
  ) -> anyhow::Result<eukhe_bend::rules::restart_turn::Reopened> {
    let interrupted = super::interrupted_run::Interrupted::parse(interrupted)?;
    let Some(hosted) = self.session.get() else {
      return Err(::core::convert::Into::into(anyhow::anyhow!(
        "the created session is not installed"
      )));
    };
    super::interrupted_run::resume(&hosted.main()?, &interrupted, cx).await
  }

  fn host_request(
    &self,
    params: &CreateParams,
    session_id: String,
    storage: SessionStorage,
  ) -> anyhow::Result<HostRequest> {
    let mut config = SessionConfig::new(
      self.config.agent_dir.clone(),
      PathBuf::from(&params.cwd),
      session_id,
      storage,
    );
    config.stored_work = params.stored_work;
    config.role = SessionRole {
      rlm_depth: params.rlm_depth.unwrap_or(0),
      rlm_max_depth: params.rlm_max_depth.unwrap_or_else(|| {
        crate::rlm_children::configured_rlm_max_depth(
          &eukhe_core::resources::settings::SettingsManager::create(
            &params.cwd,
            &self.config.agent_dir,
          ),
        )
      }),
      parent: params
        .parent_session_id
        .clone()
        .map(|session_id| ParentLink {
          session_id,
          task_id: None,
          agent_name: None,
          spawned_by_request_id: params.spawned_by_request_id.clone(),
        }),
      worker: params.worker,
      tree: params.tree.clone(),
    };
    if config.role.rlm_depth > 0 {
      config.cvar_agent = CvarAgent::Subagent {
        inherited: params.cvar_family.clone().unwrap_or_default(),
        name: params.name.clone(),
      };
    }
    config.model.clone_from(&params.model);
    config.thinking = params.thinking;
    let session_file = config
      .storage
      .directory()
      .map(|dir| dir.to_string_lossy().into_owned());
    config.prompt = params.prompt.clone();
    let rlm_children = self.rlm_subagent_host(crate::rlm_children::ParentIdentity {
      rlm_depth: config.role.rlm_depth,
      rlm_max_depth: config.role.rlm_max_depth,
      model: None,
      cwd: Some(params.cwd.clone()),
      session_id: Some(config.session_id.clone()),
      session_file,
      thinking: params.thinking.map(|level| level.as_str().to_owned()),
      child_script: params.child_script.clone(),
    });
    #[cfg(test)]
    {
      config.kernel_python = Some(crate::durable_test_support::kernel_runtime::kernel_python());
    }
    let scripted = self
      .scripted_models()
      .map_err(|error| anyhow::anyhow!("invalid create script: {error}"))?;
    let memory_summarizer = if let Some(scripted) = &scripted {
      scripted
        .chat_memory_summarizer(&self.config.agent_dir, &config.session_id)
        .map(Some)
    } else {
      eukhe_core::resources::settings::SettingsManager::create(&params.cwd, &self.config.agent_dir)
        .get_memory_chat()
        .then_some(None)
    };
    if let (Some(summarizer), true) = (memory_summarizer, config.role.has_chat_memory()) {
      config.memory = Some(self.chat_memory(&config.session_id, summarizer));
    }
    let binding = self.session.binding();
    let emit = {
      let owner = Arc::clone(&binding);
      let core = Arc::clone(&self.core);
      let events = Arc::clone(&self.events);
      move |event| {
        let mut core = lock_core(&core);
        if owner.current().is_some() {
          emit_event_locked(&mut core, &events, event);
        }
      }
    };
    config.admission = self.supervisor_admission();
    let admission_core = Arc::clone(&self.core);
    let admission_pushes = self.roster_pushes.clone();
    let admission_owner = Arc::clone(&binding);
    config.admission_state = Some(Arc::new(move |admission| {
      let mut core = lock_core(&admission_core);
      if admission_owner.current().is_none() {
        return;
      }
      core.model_admission = admission;
      drop(core);
      admission_pushes.push();
    }));
    let summary = emit.clone();
    config.summary_delta = Some(Arc::new(move |delta: &str| {
      summary(SessionEvent::CompactionSummaryDelta {
        delta: delta.to_owned(),
      });
    }));
    let late = emit.clone();
    config.late_agent_message = Some(Arc::new(move |tool_call_id: &str, message| {
      late(SessionEvent::PythonSentAgentMessage {
        tool_call_id: tool_call_id.to_owned(),
        message: message.to_json(),
      });
    }));
    let editor_permissions = self.editor_permissions.clone();
    config.editor_permission = Some(Arc::new(move |request| {
      let editor_permissions = editor_permissions.clone();
      Box::pin(async move { editor_permissions.ask(request).await })
    }));
    let progress_core = Arc::clone(&self.core);
    let progress_owner = Arc::clone(&binding);
    let progress_pushes = self.roster_pushes.clone();
    config.progress_note = Some(Arc::new(move |text: &str, at_ms: f64| {
      let mut core = lock_core(&progress_core);
      if progress_owner.current().is_none() {
        return;
      }
      core.progress_note = Some(super::summary::TimedNote {
        text: text.to_string(),
        at_ms: at_ms as u64,
      });
      drop(core);
      progress_pushes.push();
    }));
    let is_child = params.rlm_child_id.is_some();
    let has_parent = params.parent_session_id.is_some()
      || params.parent_active_session_id.is_some()
      || params.parent_session_path.is_some();
    match eukhe_bend::rules::effect_owner::route(is_child, has_parent)? {
      eukhe_bend::rules::effect_owner::Route::Relay => {
        config.ran_effect_relay = Some(super::effects::relay(
          Arc::clone(&self.core),
          Arc::clone(&self.supervisor_link),
          self.config.active_session_id.clone(),
        ));
      }
      eukhe_bend::rules::effect_owner::Route::Local => {
        let report_owner = Arc::clone(&binding);
        config.run_report = Some(Arc::new(move |report: eukhe_types::effects::RunReport| {
          let owner = Arc::clone(&report_owner);
          let send = emit.clone();
          tokio::spawn(async move {
            if let Some(hosted) = owner.current() {
              hosted.events_delivered().await;
              send(SessionEvent::RunReport {
                ran: report.ran,
                unknown: report.unknown,
              });
            }
          });
        }));
      }
      eukhe_bend::rules::effect_owner::Route::Refuse => {
        return Err(anyhow::anyhow!(
          "a subagent session needs a parent to record effects in the root ledger"
        ));
      }
    }
    let mut request = HostRequest {
      binding,
      config,
      scripted,
      rlm_children,
      own_summary: Arc::default(),
    };
    self.wire_session_host(&mut request);
    Ok(request)
  }

  fn supervisor_admission(&self) -> Option<eukhe_core::session::admission::AdmissionHandle> {
    (!self.config.supervisor_socket_path.as_os_str().is_empty()).then(|| {
      eukhe_core::session::admission::AdmissionHandle::new(Arc::new(
        crate::models::provider_admission::LinkAdmission::new(
          self.config.supervisor_socket_path.clone(),
          self.config.token.clone(),
        ),
      ))
    })
  }

  fn chat_memory(
    &self,
    session_id: &str,
    scripted: Option<durable_host::ScriptedSummarizer>,
  ) -> eukhe_core::session::memory::Memory {
    let agent_dir = self.config.agent_dir.clone();
    let summarizer: Arc<dyn eukhe_core::session::memory::Summarizer> =
      match (scripted, self.supervisor_admission()) {
        (Some(scripted), _) => Arc::new(scripted),
        (None, Some(admission)) => Arc::new(
          eukhe_core::session::memory::SettingsSummarizer::new(agent_dir, admission)
            .for_session(session_id),
        ),
        (None, None) => Arc::new(
          eukhe_core::session::memory::SettingsSummarizer::in_process(agent_dir)
            .for_session(session_id),
        ),
      };
    eukhe_core::session::memory::Memory::for_session(&self.config.agent_dir, summarizer)
  }

  /// # Errors
  fn scripted_models(&self) -> Result<Option<durable_host::ScriptedModels>, FauxScriptError> {
    let Some(script) = &self.config.script else {
      return Ok(None);
    };
    if let Some(scripted) = self.scripted_models.get() {
      return Ok(Some(scripted.clone()));
    }
    let parsed = durable_host::ScriptedModels::parse(script)?;
    Ok(Some(self.scripted_models.get_or_init(|| parsed).clone()))
  }

  /// # Errors
  pub(crate) async fn open_hosted(
    &self,
    params: &CreateParams,
    cx: &Context,
  ) -> Result<Arc<HostedSession>, CommandFailure> {
    let (session_id, storage) = params.storage();
    let request = self
      .host_request(params, session_id, storage)
      .map_err(|error| CommandFailure::plain(format!("{error:#}")))?;
    let model = params.model.as_ref().filter(|model| {
      !request
        .scripted
        .as_ref()
        .is_some_and(|script| script.overrides(Some(model)))
    });
    let hosted = match HostedSession::open(request, &self.config.agent_dir, cx).await {
      Ok(hosted) => Arc::new(hosted),
      Err(durable_host::HostError::Lease(error)) => {
        return Err(crate::hold_refusal::lease_failure(&error));
      }
      Err(error) => return Err(CommandFailure::plain(error.to_string())),
    };
    let configured = async {
      let session = hosted.session()?;
      if let Some(RecoveredSession::Legacy { name: Some(name) }) = session.opened_from() {
        meta::set_session_name(hosted.harness(), Some(name.clone()), cx).await?;
      }
      if session.opened_from().is_some() && (model.is_some() || params.thinking.is_some()) {
        reconfigure_main(&hosted, model, params.thinking, cx).await?;
      }
      apply_create_budget(&hosted, &params.budget)
        .await
        .map_err(|error| anyhow::anyhow!("the session's budget was not set: {error}"))?;
      if let Some(autonomous) = &params.autonomous {
        enable_autonomous(&hosted, autonomous, cx).await?;
      }
      if let Some(acceptance) = &params.acceptance {
        seed_checks(&hosted, acceptance, cx).await?;
      }
      Ok::<_, anyhow::Error>(())
    }
    .await;
    if let Err(error) = configured {
      let _ = hosted.close(cx).await;
      return Err(error.into());
    }
    Ok(hosted)
  }

  /// # Errors
  pub(crate) async fn install_hosted(
    &self,
    hosted: Arc<HostedSession>,
    params: &CreateParams,
    cx: &Context,
  ) -> Result<(), CommandFailure> {
    let _side_questions = self.suspend_side_questions();
    let installed = async {
      if let Some(name) = &params.name {
        meta::set_session_name(hosted.harness(), Some(name.trim().to_string()), cx).await?;
      }
      let session_meta = meta::read_session_meta(hosted.harness(), cx).await?;
      if let Some(parent) = &params.parent_session_path {
        let lineage = meta::Lineage {
          parent_session_path: parent.clone(),
          parent_session_id: params.parent_session_id.clone(),
          parent_active_session_id: params.parent_active_session_id.clone(),
          rlm_depth: params.rlm_depth.unwrap_or(1),
          worker: params.worker,
        };
        if session_meta.parent_session_path.as_ref() != Some(parent)
          || session_meta.parent_session_id != lineage.parent_session_id
          || session_meta.parent_active_session_id != lineage.parent_active_session_id
          || session_meta.rlm_depth != Some(lineage.rlm_depth)
          || session_meta.worker != lineage.worker
        {
          meta::record_lineage(hosted.harness(), lineage, cx).await?;
        }
      }
      if session_meta.archived {
        meta::clear_archived(hosted.harness(), cx).await?;
      }
      let main = hosted.main()?;
      let withdrawn =
        durable_host::suspended::read_suspended(hosted.harness(), main.id(), cx).await?;
      let inputs = super::WorkerInputs::new(&hosted, &self.core, &self.events)?;
      let turn = eukhe_core::session::submission::withdrawn::InputTurn::enter(&inputs).await;
      let mut previous = None;
      hosted
        .show(&main, self.bridge_sink(), |core| {
          previous = self.session.replace(Arc::clone(&hosted));
          core.reset_activity();
          core.session_id = hosted.session_id().to_string();
          core.session_dir = hosted.storage_dir().map(Path::to_path_buf);
          core.session_name = session_meta.name;
          core.anthropic_warning_shown = session_meta.anthropic_warning_shown;
          core.created_at = Some(crate::util::iso_from_unix_ms(crate::util::now_ms()));
          core.cwd.clone_from(&params.cwd);
          core.rlm_depth = params.rlm_depth.unwrap_or(0);
          core.runtime_kind = if params.rlm_child_id.is_some() {
            RuntimeKind::Subagent
          } else {
            RuntimeKind::TopLevel
          };
          core.rlm_child_id.clone_from(&params.rlm_child_id);
          core
            .parent_active_session_id
            .clone_from(&params.parent_active_session_id);
          core.parent_session_id.clone_from(&params.parent_session_id);
          core
            .parent_session_path
            .clone_from(&params.parent_session_path);
          core.tree.clone_from(&params.tree);
          core.child_script.clone_from(&params.child_script);
          core.prompt = params.prompt.clone();
          core.scoped_models = self.resolve_scoped_models(params);
          let tier = Some(hosted.deps().settings.manager().get_default_service_tier());
          core.service_tier = tier;
          core.active_service_tier = tier;
          core.suspended = withdrawn
            .suspended
            .iter()
            .map(durable_host::suspended::WithdrawnInput::queued)
            .collect();
          core.held = withdrawn
            .held
            .iter()
            .map(durable_host::suspended::WithdrawnInput::queued)
            .collect();
          core.last_activity_ms = crate::util::now_ms();
        })
        .await?;
      drop(turn);
      Ok::<_, anyhow::Error>(previous)
    }
    .await;
    let previous = match installed {
      Ok(previous) => previous,
      Err(error) => {
        let _ = hosted.close(cx).await;
        return Err(error.into());
      }
    };
    self
      .follow_memory_updates(hosted.deps().memory.as_ref())
      .await;
    self.follow_state_tree(Some(&hosted)).await;
    self.follow_budget(Some(&hosted)).await;
    crate::observation::roster_activity::spawn_job_pulse_watch(
      hosted.deps().jobs.pulse(),
      self.roster_pushes.clone(),
    );
    self.watch_harness_end(&hosted);
    if let Some(previous) = previous {
      if let Err(error) = previous.close(cx).await {
        eprintln!("eukhe-daemon worker: closing the replaced session failed: {error}");
      }
    }
    let model = {
      let core = lock_core(&self.core);
      super::shown_model(&core, &self.session)
    };
    if let Some(meter) = model
      .as_ref()
      .and_then(crate::commands::state_getters::ContextMeter::of_model)
    {
      let _ = tokio::task::spawn_blocking(move || meter.tokenizer.count_text("warm")).await;
    }
    let mut core = lock_core(&self.core);
    core.created = true;
    core.shutdown_requested = false;
    let summary = self.summary_snapshot_locked(&core);
    self.park_notify.notify_one();
    drop(core);
    hosted.publish_own_summary(&summary.finish());
    self.deliver_owed_reply();
    Ok(())
  }

  fn resolve_scoped_models(&self, params: &CreateParams) -> Arc<[Value]> {
    let settings_patterns;
    let patterns = if let Some(patterns) = params.model_patterns.as_deref() {
      patterns
    } else {
      settings_patterns = eukhe_core::resources::settings::SettingsManager::create(
        &params.cwd,
        &self.config.agent_dir,
      )
      .get_enabled_models()
      .unwrap_or_default();
      &settings_patterns
    };
    if patterns.is_empty() {
      return Arc::default();
    }
    let registry = crate::commands::state_getters::worker_model_registry(&self.config.agent_dir);
    let available = registry.get_available();
    eukhe_core::providers::models::resolve_model_scope_from_models(patterns, &available)
      .iter()
      .map(|scoped| json!(scoped))
      .collect()
  }

  pub(super) fn start_herdr_reporter(
    &self,
    config: crate::observation::herdr::HerdrConfig,
    active: bool,
    session_ref: crate::observation::herdr::HerdrSessionRef,
  ) -> crate::observation::herdr::HerdrReporter {
    let generation = self
      .herdr_generation
      .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
      + 1;
    let reporter = crate::observation::herdr::HerdrReporter::start(
      config,
      session_ref.clone(),
      generation,
      Arc::clone(&self.herdr_generation),
    );
    reporter.session_started(active, session_ref);
    reporter
  }

  pub(super) fn rebind_herdr_reporter(&self, payload: &Value) {
    let herdr_config = client_herdr_config(payload);
    let spawned_as_child = payload
      .get("rlmDepth")
      .and_then(Value::as_u64)
      .is_some_and(|depth| depth > 0);
    if spawned_as_child {
      *self
        .herdr
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) =
        crate::observation::herdr::HerdrReporter::default();
      return;
    }
    let Some(config) = herdr_config else {
      let mut slot = self
        .herdr
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
      if !slot.enabled() {
        *slot = crate::observation::herdr::HerdrReporter::default();
      }
      return;
    };
    let (active, session_ref) = {
      let core = lock_core(&self.core);
      (core.is_busy(), Worker::herdr_session_ref(&core))
    };
    let mut slot = self
      .herdr
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner);
    *slot = self.start_herdr_reporter(config, active, session_ref);
  }
}

pub(super) fn client_herdr_config(
  payload: &Value,
) -> Option<crate::observation::herdr::HerdrConfig> {
  let client_env: std::collections::BTreeMap<String, String> = payload
    .get("env")
    .cloned()
    .and_then(|env| serde_json::from_value(env).ok())
    .map_or_default(|env| crate::observation::herdr::filter_client_env(&env));
  crate::observation::herdr::HerdrConfig::from_env(&client_env)
}

async fn reconfigure_main(
  hosted: &HostedSession,
  model: Option<&ModelRequest>,
  thinking: Option<ModelThinkingLevel>,
  cx: &Context,
) -> anyhow::Result<()> {
  let main = hosted.main()?;
  let mut change = AgentChange::default();
  if let Some(request) = model {
    let settings = hosted.deps().settings.manager();
    let Some(resolved) = eukhe_core::session::resolve_session_model(
      &hosted.deps().models,
      &settings,
      Some(request),
      thinking.map_or(
        eukhe_core::session::ThinkingRequest::Default,
        eukhe_core::session::ThinkingRequest::Explicit,
      ),
      cx,
    )
    .await?
    else {
      return Err(::core::convert::Into::into(anyhow::anyhow!(
        "Model \"{}\" not found",
        request.pattern
      )));
    };
    change.model = FieldChange::Set(resolved.model);
    change.thinking_level = FieldChange::Set(thinking.unwrap_or(resolved.thinking));
  } else if let Some(thinking) = thinking {
    change.thinking_level = FieldChange::Set(thinking);
  }
  main.configure(change, cx).await?;
  Ok(())
}

async fn seed_checks(
  hosted: &HostedSession,
  seed: &AcceptanceSeed,
  cx: &Context,
) -> anyhow::Result<()> {
  let main = hosted.main()?;
  seed_acceptance(hosted.harness(), main.id(), seed, &hosted.deps().cwd, cx).await?;
  Ok(())
}

async fn enable_autonomous(
  hosted: &HostedSession,
  config: &AgentAutonomousConfig,
  cx: &Context,
) -> anyhow::Result<()> {
  let main = hosted.main()?;
  if !autonomous_state(hosted.harness(), main.id(), cx)
    .await?
    .enabled
  {
    configure_autonomous(
      hosted.harness(),
      &hosted.deps().budget,
      main.id(),
      config.clone(),
      &hosted.deps().cwd,
      cx,
    )
    .await?;
  }
  Ok(())
}

fn create_payload_rlm_depth(
  payload: &Value,
) -> Result<(Option<u32>, Option<u32>), CreatePayloadError> {
  fn parse(payload: &Value, key: &'static str) -> Result<Option<u32>, CreatePayloadError> {
    match payload.get(key) {
      None | Some(Value::Null) => Ok(None),
      Some(value) => value
        .as_u64()
        .and_then(|value| u32::try_from(value).ok())
        .map(Some)
        .ok_or(CreatePayloadError::RlmDepth { key }),
    }
  }
  let depth = parse(payload, "rlmDepth")?;
  let max_depth = parse(payload, "rlmMaxDepth")?;
  Ok((depth, max_depth))
}

fn field<T: serde::de::DeserializeOwned>(
  payload: &Value,
  key: &'static str,
) -> Result<Option<T>, CreatePayloadError> {
  payload
    .get(key)
    .filter(|value| !value.is_null())
    .map(|value| serde_json::from_value(value.clone()))
    .transpose()
    .map_err(|source| CreatePayloadError::Field { key, source })
}

#[cfg(test)]
#[path = "create_tests.rs"]
mod tests;
