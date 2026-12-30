use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use eukhe_ai::models::Models;
use eukhe_durable::harness::types::{Clock, ModelRef, ToolExecutionApi};
use eukhe_durable::harness::{Conversation, Harness};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_types::pi_ai::ModelThinkingLevel;
use futures::future::BoxFuture;
use serde_json::Value;

use crate::budget::BudgetGate;
use crate::execution::kernel::{HostRequestHandlers, KernelPythonSkill};
use crate::orchestration::children::RlmSubagentHost;
use crate::orchestration::cron::rlm_heartbeat::KernelCronWiring;
use crate::resources::LoadedResources;
use crate::session::memory::{Memory, MemoryRole};
use crate::session::settings::EukheSettings;

#[cfg(test)]
#[path = "../../tests/support/kernel_runtime.rs"]
mod kernel_runtime;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParentLink {
  pub session_id: String,
  pub task_id: Option<String>,
  pub agent_name: Option<String>,
  pub spawned_by_request_id: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionRole {
  pub rlm_depth: u32,
  pub rlm_max_depth: u32,
  pub parent: Option<ParentLink>,
  pub worker: bool,
  pub tree: Option<eukhe_types::daemon::agent_tree::TreePlace>,
}

impl SessionRole {
  #[must_use]
  pub fn has_chat_memory(&self) -> bool {
    self.is_root() || self.worker
  }

  #[must_use]
  pub fn is_root(&self) -> bool {
    self.rlm_depth == 0
  }

  #[must_use]
  pub fn memory_role(&self) -> MemoryRole {
    if self.has_chat_memory() {
      MemoryRole::Root
    } else {
      MemoryRole::Subagent
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionShape {
  Single,
  Main,
}

impl SessionShape {
  #[must_use]
  pub fn of(role: &SessionRole, settings: &crate::resources::settings::SettingsManager) -> Self {
    if role.is_root() && settings.is_main_worker_shape() {
      Self::Main
    } else {
      Self::Single
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionHost {
  Resident,
  EndsWithRuns,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredWork {
  Resume,
  Stop,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionStorage {
  Jsonl {
    dir: PathBuf,
    fsync: bool,
  },
  Saved {
    location: crate::storage::SessionLocation,
    fsync: bool,
  },
  Memory,
}

impl SessionStorage {
  #[must_use]
  pub fn directory(&self) -> Option<std::borrow::Cow<'_, std::path::Path>> {
    match self {
      Self::Memory => None,
      Self::Jsonl { dir, .. } => Some(std::borrow::Cow::Borrowed(dir)),
      Self::Saved { location, .. } => Some(std::borrow::Cow::Owned(location.storage_dir())),
    }
  }
}

#[derive(Clone, Debug, Default)]
pub struct PromptConfig {
  pub custom_system_prompt: Option<crate::resources::SystemPromptInput>,
  pub append_system_prompt: Vec<crate::resources::SystemPromptInput>,
  pub guidelines: Vec<String>,
  pub generic_mcp_servers: Vec<String>,
  pub allow_recursion: Option<bool>,
  pub additional_skill_paths: Vec<String>,
  pub additional_prompt_paths: Vec<String>,
  pub extra_builtin_skill_overrides: Vec<String>,
  pub no_skills: bool,
  pub no_prompt_templates: bool,
  pub no_context_files: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRequest {
  pub provider: Option<String>,
  pub pattern: String,
}

impl From<ModelRef> for ModelRequest {
  fn from(model: ModelRef) -> Self {
    Self {
      provider: Some(model.provider),
      pattern: model.model_id,
    }
  }
}

pub type SummaryDeltaSink = Arc<dyn Fn(&str) + Send + Sync>;

pub type LateAgentMessageSink =
  Arc<dyn Fn(&str, crate::execution::kernel::shared::KernelSentAgentMessage) + Send + Sync>;

pub type ProgressNoteSink = Arc<dyn Fn(&str, f64) + Send + Sync>;

pub type JobSettledSink = Arc<
  dyn Fn(eukhe_types::job::JobSettled, crate::orchestration::jobs::NoticeAdmission) + Send + Sync,
>;

pub type EditorPermissionSink = Arc<
  dyn Fn(
      eukhe_types::effects::EditorPermissionRequest,
    ) -> BoxFuture<'static, eukhe_types::effects::EditorVerdict>
    + Send
    + Sync,
>;

#[derive(Clone)]
pub struct SessionConfig {
  pub agent_dir: PathBuf,
  pub cwd: PathBuf,
  pub session_id: String,
  pub storage: SessionStorage,
  pub role: SessionRole,
  pub cvar_agent: crate::session::cvar_agent::CvarAgent,
  pub model: Option<ModelRequest>,
  pub thinking: Option<ModelThinkingLevel>,
  pub memory: Option<Memory>,
  pub children: Option<Arc<dyn RlmSubagentHost>>,
  pub prompt: PromptConfig,
  pub models: Option<Models>,
  pub mcp: Option<Arc<Mutex<crate::providers::mcp::McpManager>>>,
  pub now: Option<Clock>,
  pub admission: Option<crate::session::admission::AdmissionHandle>,
  pub admission_state: Option<crate::session::admission_gate::AdmissionStateSink>,
  pub summary_delta: Option<SummaryDeltaSink>,
  pub cron: Option<KernelCronWiring>,
  pub extra_host_handlers: Option<HostRequestHandlers>,
  pub late_agent_message: Option<LateAgentMessageSink>,
  pub progress_note: Option<ProgressNoteSink>,
  pub job_settled: Option<JobSettledSink>,
  pub editor_permission: Option<EditorPermissionSink>,
  pub ran_effect_relay: Option<crate::execution::ran_effects::RanEffectRelay>,
  pub run_report: Option<crate::execution::ran_effects::RunReportSink>,
  pub prewarm_kernel: bool,
  pub kernel_python: Option<PathBuf>,
  pub host: SessionHost,
  pub stored_work: StoredWork,
  pub run_kind: eukhe_types::budget::RunKind,
  #[cfg(feature = "desktop")]
  pub desktop: crate::execution::computer::DesktopPort,
}

impl SessionConfig {
  #[must_use]
  pub fn new(
    agent_dir: impl Into<PathBuf>,
    cwd: impl Into<PathBuf>,
    session_id: impl Into<String>,
    storage: SessionStorage,
  ) -> Self {
    Self {
      agent_dir: agent_dir.into(),
      cwd: cwd.into(),
      session_id: session_id.into(),
      storage,
      role: SessionRole::default(),
      cvar_agent: crate::session::cvar_agent::CvarAgent::Root,
      model: None,
      thinking: None,
      memory: None,
      summary_delta: None,
      children: None,
      prompt: PromptConfig::default(),
      models: None,
      mcp: None,
      now: None,
      admission: None,
      admission_state: None,
      cron: None,
      extra_host_handlers: None,
      late_agent_message: None,
      progress_note: None,
      job_settled: None,
      editor_permission: None,
      ran_effect_relay: None,
      run_report: None,
      prewarm_kernel: false,
      host: SessionHost::Resident,
      stored_work: StoredWork::Resume,
      run_kind: eukhe_types::budget::RunKind::Interactive,
      #[cfg(feature = "desktop")]
      desktop: crate::execution::computer::DesktopPort::System,
      #[cfg(test)]
      kernel_python: Some(kernel_runtime::kernel_python()),
      #[cfg(not(test))]
      kernel_python: None,
    }
  }
}

#[derive(Clone, Default)]
pub struct HarnessCell {
  inner: Arc<Mutex<Option<(Harness, Conversation)>>>,
  pub(crate) wait_inputs: Arc<crate::orchestration::jobs::WaitInputs>,
}

impl HarnessCell {
  #[must_use]
  pub fn get(&self) -> Option<Harness> {
    self.lock().as_ref().map(|(harness, _)| harness.clone())
  }

  #[must_use]
  pub fn root(&self) -> Option<Conversation> {
    self.lock().as_ref().map(|(_, root)| root.clone())
  }

  /// # Errors
  pub fn require(&self) -> SessionResult<Harness> {
    self
      .get()
      .ok_or_else(|| SessionError::error("Harness is closed"))
  }

  pub(crate) fn set(&self, harness: Harness, root: Conversation) {
    *self.lock() = Some((harness, root));
  }

  pub(crate) fn clear(&self) {
    self.lock().take();
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, Option<(Harness, Conversation)>> {
    self.inner.lock().unwrap_or_else(PoisonError::into_inner)
  }
}

#[derive(Clone, Default)]
pub(crate) struct SessionClosing {
  closing: Arc<tokio::sync::RwLock<bool>>,
}

impl SessionClosing {
  pub(crate) async fn begin(&self) {
    *self.closing.write().await = true;
  }

  pub(crate) async fn admit<F: Future>(&self, admission: impl FnOnce() -> F) -> Option<F::Output> {
    let closing = self.closing.read().await;
    if *closing {
      return None;
    }
    Some(admission().await)
  }

  pub(crate) async fn begun(&self) -> bool {
    *self.closing.read().await
  }
}

#[derive(Clone)]
pub struct HostCall {
  pub data: Value,
  pub cell_source_code: Option<String>,
  pub call: Option<Arc<dyn ToolExecutionApi>>,
  pub signal: Option<crate::execution::kernel::cancellation::AbortSignal>,
}

pub type HostCallHandler =
  Arc<dyn Fn(HostCall) -> BoxFuture<'static, anyhow::Result<Value>> + Send + Sync>;

#[derive(Clone, Default)]
pub struct HostRequestRegistry {
  handlers: Arc<Mutex<HashMap<String, HostCallHandler>>>,
}

impl HostRequestRegistry {
  pub fn register(&self, request_type: impl Into<String>, handler: HostCallHandler) {
    self.lock().insert(request_type.into(), handler);
  }

  #[must_use]
  pub fn get(&self, request_type: &str) -> Option<HostCallHandler> {
    self.lock().get(request_type).cloned()
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, HostCallHandler>> {
    self.handlers.lock().unwrap_or_else(PoisonError::into_inner)
  }
}

#[derive(Clone)]
pub struct OpenedSession {
  pub harness: Harness,
  pub root: Conversation,
  pub main: Conversation,
  pub deps: Arc<HostDeps>,
  pub stored_work: StoredWork,
}

pub type ServiceStop = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

pub type ServiceStart =
  Box<dyn FnOnce(OpenedSession) -> BoxFuture<'static, SessionResult<Option<ServiceStop>>> + Send>;

pub struct HostDeps {
  pub agent_dir: PathBuf,
  pub cwd: PathBuf,
  pub session_id: String,
  pub(crate) claims: Arc<crate::execution::claims::Claims>,
  pub storage_dir: Option<PathBuf>,
  pub role: SessionRole,
  pub shape: SessionShape,
  pub settings: Arc<EukheSettings>,
  pub models: Models,
  pub memory: Option<Memory>,
  pub children: Option<Arc<dyn RlmSubagentHost>>,
  pub prompt: PromptConfig,
  pub summary_delta: Option<SummaryDeltaSink>,
  pub resources: Arc<LoadedResources>,
  pub generic_mcp_servers: Vec<String>,
  pub mcp: Arc<Mutex<crate::providers::mcp::McpManager>>,
  pub python_skills: Vec<KernelPythonSkill>,
  pub cron: Option<KernelCronWiring>,
  pub extra_host_handlers: Option<HostRequestHandlers>,
  pub late_agent_message: Option<LateAgentMessageSink>,
  pub progress_note: Option<ProgressNoteSink>,
  pub job_settled: Option<JobSettledSink>,
  pub editor_permission: Option<EditorPermissionSink>,
  pub ran_effect_relay: Option<crate::execution::ran_effects::RanEffectRelay>,
  pub run_report: Option<crate::execution::ran_effects::RunReportSink>,
  pub prewarm_kernel: bool,
  pub kernel_python: Option<PathBuf>,
  pub kernel_unavailable: Option<crate::execution::kernel::KernelUnavailable>,
  pub host: SessionHost,
  pub harness: HarnessCell,
  pub host_requests: HostRequestRegistry,
  services: Mutex<Vec<ServiceStart>>,
  pub provider_runtime: OnceLock<Arc<crate::session::models::provider::ProviderRuntime>>,
  pub(crate) explicit_model: std::sync::atomic::AtomicBool,
  pub semantic_edges: Arc<crate::session::observe::semantic_edges::SemanticEdgeRecorder>,
  pub(crate) rlm_kernels: OnceLock<Weak<crate::execution::rlm::KernelPool>>,
  pub(crate) optchat: OnceLock<Weak<crate::orchestration::optchat::OptChat>>,
  pub(crate) compaction_barrier: OnceLock<ObserverBarrier>,
  pub(crate) runs_barrier: OnceLock<ObserverBarrier>,
  pub jobs: crate::orchestration::jobs::JobTable,
  pub(crate) state_tree: OnceLock<Weak<crate::session::LiveStateTree>>,
  pub(crate) closing: SessionClosing,
  pub tool_surface: crate::execution::tool_surface::ToolSurface,
  pub auxiliary_notices: crate::session::context::compaction::auxiliary_model::AuxiliaryNotices,
  pub run_pause: Arc<crate::orchestration::children::RunPause>,
  pub budget: Arc<BudgetGate>,
  pub checks: tokio::sync::broadcast::Sender<eukhe_types::daemon::agent_tree::CheckProgress>,
  pub turn_snapshots: Option<Arc<crate::storage::undo::TurnSnapshots>>,
  #[cfg(feature = "desktop")]
  pub(crate) desktop: crate::execution::computer::DesktopPort,
}

pub(crate) type ObserverBarrier =
  Arc<dyn Fn() -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

const CHECK_FEED_CAPACITY: usize = 64;

pub(crate) struct ResolvedServices {
  pub storage_dir: Option<PathBuf>,
  pub settings: Arc<EukheSettings>,
  pub models: Models,
  pub resources: Arc<LoadedResources>,
  pub generic_mcp_servers: Vec<String>,
  pub mcp: Arc<Mutex<crate::providers::mcp::McpManager>>,
  pub python_skills: Vec<KernelPythonSkill>,
  pub semantic_edges: Arc<crate::session::observe::semantic_edges::SemanticEdgeRecorder>,
  pub kernel_unavailable: Option<crate::execution::kernel::KernelUnavailable>,
  pub budget: Arc<BudgetGate>,
}

impl HostDeps {
  pub(crate) fn new(config: &SessionConfig, services: ResolvedServices) -> Self {
    let harness = HarnessCell::default();
    let turn_snapshots = (config.role.is_root() && services.storage_dir.is_some())
      .then(|| {
        crate::storage::undo::TurnSnapshots::open(
          &config.agent_dir,
          &config.session_id,
          &config.cwd,
        )
      })
      .flatten()
      .map(Arc::new);
    Self {
      run_pause: Arc::new(crate::orchestration::children::RunPause::new(
        harness.clone(),
      )),
      agent_dir: config.agent_dir.clone(),
      cwd: config.cwd.clone(),
      session_id: config.session_id.clone(),
      claims: Arc::new(crate::execution::claims::Claims::new(
        &config.agent_dir,
        &config.session_id,
      )),
      storage_dir: services.storage_dir,
      role: config.role.clone(),
      shape: SessionShape::of(&config.role, &services.settings.manager()),
      settings: services.settings,
      summary_delta: config.summary_delta.clone(),
      models: services.models,
      memory: config.memory.clone(),
      children: config.children.clone(),
      prompt: config.prompt.clone(),
      resources: services.resources,
      generic_mcp_servers: services.generic_mcp_servers,
      mcp: services.mcp,
      python_skills: services.python_skills,
      cron: config.cron.clone(),
      extra_host_handlers: config.extra_host_handlers.clone(),
      late_agent_message: config.late_agent_message.clone(),
      progress_note: config.progress_note.clone(),
      job_settled: config.job_settled.clone(),
      editor_permission: config.editor_permission.clone(),
      ran_effect_relay: config.ran_effect_relay.clone(),
      run_report: config.run_report.clone(),
      prewarm_kernel: config.prewarm_kernel,
      host: config.host,
      kernel_python: config.kernel_python.clone(),
      #[cfg(feature = "desktop")]
      desktop: config.desktop.clone(),
      kernel_unavailable: services.kernel_unavailable,
      harness: harness.clone(),
      host_requests: HostRequestRegistry::default(),
      services: Mutex::new(Vec::new()),
      provider_runtime: std::sync::OnceLock::new(),
      explicit_model: std::sync::atomic::AtomicBool::new(config.model.is_some()),
      rlm_kernels: OnceLock::new(),
      optchat: OnceLock::new(),
      compaction_barrier: OnceLock::new(),
      runs_barrier: OnceLock::new(),
      closing: SessionClosing::default(),
      jobs: crate::orchestration::jobs::JobTable::new(harness),
      state_tree: OnceLock::new(),
      tool_surface: crate::execution::tool_surface::ToolSurface::default(),
      auxiliary_notices:
        crate::session::context::compaction::auxiliary_model::AuxiliaryNotices::default(),
      semantic_edges: services.semantic_edges,
      budget: services.budget,
      checks: tokio::sync::broadcast::Sender::new(CHECK_FEED_CAPACITY),
      turn_snapshots,
    }
  }

  pub fn add_service(&self, start: ServiceStart) {
    self
      .services
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push(start);
  }

  #[must_use]
  pub fn blocking_budget(&self) -> std::time::Duration {
    self.settings.manager().get_tool_blocking_budget()
  }

  pub async fn observers_settled(&self) {
    if let Some(barrier) = self.compaction_barrier.get() {
      barrier().await;
    }
  }

  pub async fn runs_settled(&self) {
    if let Some(barrier) = self.runs_barrier.get() {
      barrier().await;
    }
  }

  #[must_use]
  pub fn kernel_unavailable_notice(&self) -> Option<String> {
    if !self.role.is_root() {
      return None;
    }
    self
      .kernel_unavailable
      .as_ref()
      .map(crate::execution::rlm::kernel_unavailable_notice::notice_text)
  }

  pub async fn begin_close(&self) {
    self.closing.begin().await;
  }

  pub(crate) fn take_services(&self) -> Vec<ServiceStart> {
    std::mem::take(&mut *self.services.lock().unwrap_or_else(PoisonError::into_inner))
  }
}
