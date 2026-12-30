use std::path::PathBuf;
use std::sync::Arc;

use eukhe_core::session::{self, sdk};
use eukhe_core::storage::undo;
use futures::FutureExt;
use tokio::sync::mpsc;

pub use eukhe_ai::models::Models;
pub use eukhe_chord::context;
pub use eukhe_core::acceptance::{AcceptanceReport, AcceptanceUpdates};
pub use eukhe_core::budget::{BudgetError, BudgetScope, RunError, RunStart};
pub use eukhe_core::execution::ran_effects::RunReportSink;
pub use eukhe_core::session::sdk::{
  AgentEvent, AgentEventBatch, ConversationId, EffectKind, EffectResolution, RanEffect,
  RanEffectUpdates, SessionError, SessionResult, SnapshotEvent, UnknownEffect,
  UnknownEffectUpdates,
};
pub use eukhe_core::session::{
  create_models, EditorPermissionSink, ModelRequest, OpenError, PromptConfig, SessionModels,
  SessionStorage, StoredWork,
};
pub use eukhe_core::storage::undo::UndoError;
pub use eukhe_types::acceptance::{
  owner_checks, AcceptanceCheck, AcceptanceEnd, AcceptanceLabel, AcceptanceSeed, AcceptanceState,
  AttackMark, AttackOutcome, CheckResult, CheckSpec, CheckVerdict, ProtectedFile, StrengthBar,
  StrengthMark, Survivor,
};
pub use eukhe_types::budget;
pub use eukhe_types::daemon::BudgetAudit;
pub use eukhe_types::effects::{ledger_text, run_report_text, RunReport};
pub use eukhe_types::pi_ai::{Model, ModelThinkingLevel};
pub use eukhe_types::undo::{DiffScope, TurnDiffReply, UndoReply};

use budget::{BudgetAmounts, BudgetReport, PlanNotice, RunKind, RunLimits};
use context::Context;

#[derive(Clone)]
pub struct SessionConfig {
  pub agent_dir: PathBuf,
  pub cwd: PathBuf,
  pub session_id: String,
  pub storage: SessionStorage,
  pub model: Option<ModelRequest>,
  pub models: Option<Models>,
  pub thinking: Option<ModelThinkingLevel>,
  pub prompt: PromptConfig,
  pub editor_permission: Option<EditorPermissionSink>,
  pub run_report: Option<RunReportSink>,
  pub stored_work: StoredWork,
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
      model: None,
      models: None,
      thinking: None,
      prompt: PromptConfig::default(),
      editor_permission: None,
      run_report: None,
      stored_work: StoredWork::Resume,
    }
  }
}

pub struct EukheSession(session::EukheSession);

#[derive(Clone, Debug)]
pub struct Conversation(sdk::Conversation);

impl Conversation {
  #[must_use]
  pub fn id(&self) -> ConversationId {
    self.0.id()
  }

  /// # Errors
  pub async fn wait_for_idle(&self, cx: &Context) -> SessionResult<()> {
    self.0.wait_for_idle(cx).await
  }
}

impl EukheSession {
  #[must_use]
  pub fn id(&self) -> &str {
    &self.0.deps().session_id
  }

  #[must_use]
  pub fn main(&self) -> Conversation {
    Conversation(self.0.main())
  }

  #[must_use]
  pub fn root(&self) -> Conversation {
    Conversation(self.0.root().clone())
  }

  /// # Errors
  pub fn conversation_id(&self, conversation: &Conversation) -> SessionResult<ConversationId> {
    self.0.conversation_id(&conversation.0)
  }

  /// # Errors
  pub async fn set_main(&self, conversation: &Conversation, cx: &Context) -> SessionResult<()> {
    self.0.set_main(&conversation.0, cx).await
  }

  /// # Errors
  pub async fn reload_main(&self, cx: &Context) -> SessionResult<Conversation> {
    self.0.reload_main(cx).await.map(Conversation)
  }

  /// # Errors
  pub async fn acceptance_state(
    &self,
    conversation: &Conversation,
    cx: &Context,
  ) -> SessionResult<AcceptanceState> {
    self.0.acceptance_state(&conversation.0, cx).await
  }

  /// # Errors
  pub async fn acceptance_report(
    &self,
    conversation: &Conversation,
    base: u64,
    cx: &Context,
  ) -> SessionResult<AcceptanceReport> {
    self.0.acceptance_report(&conversation.0, base, cx).await
  }

  /// # Errors
  pub async fn set_acceptance(
    &self,
    conversation: &Conversation,
    specs: Vec<CheckSpec>,
    max_returns: Option<u64>,
    cx: &Context,
  ) -> SessionResult<AcceptanceState> {
    self
      .0
      .set_acceptance(&conversation.0, specs, max_returns, cx)
      .await
  }

  /// # Errors
  pub fn watch_acceptance_updates(
    &self,
    conversation: &Conversation,
    cx: &Context,
  ) -> SessionResult<AcceptanceUpdates> {
    self.0.watch_acceptance_updates(&conversation.0, cx)
  }

  /// # Errors
  pub async fn close(&self, cx: &Context) -> SessionResult<()> {
    self.0.close(cx).await
  }
}

#[must_use]
pub fn new_session_id() -> String {
  uuid::Uuid::now_v7().to_string()
}

/// # Errors
pub async fn open_session(config: SessionConfig, cx: &Context) -> Result<EukheSession, OpenError> {
  if let Some(reason) = cx.abort_signal().and_then(|signal| signal.reason()) {
    return Err(SessionError::Aborted(reason).into());
  }
  if !eukhe_types::session::is_valid_session_id(&config.session_id) {
    return Err(SessionError::type_error("The session ID must be a single file name").into());
  }
  let cwd = tokio::fs::canonicalize(&config.cwd)
    .await
    .map_err(SessionError::other)?;
  if cwd.to_str().is_none()
    || !tokio::fs::metadata(&cwd)
      .await
      .map_err(SessionError::other)?
      .is_dir()
  {
    return Err(SessionError::type_error("The working directory must be a UTF-8 directory").into());
  }
  let mut options = session::SessionConfig::new(
    std::path::absolute(config.agent_dir).map_err(SessionError::other)?,
    cwd,
    config.session_id,
    config.storage,
  );
  options.run_kind = RunKind::Sdk;
  options.model = config.model;
  options.models = config.models;
  options.thinking = config.thinking;
  options.prompt = config.prompt;
  options.editor_permission = config.editor_permission;
  options.run_report = config.run_report;
  options.stored_work = config.stored_work;
  session::open_session(options, cx).await.map(EukheSession)
}

/// # Errors
pub async fn prompt(
  session: &EukheSession,
  conversation: &Conversation,
  text: &str,
  cx: &Context,
) -> anyhow::Result<()> {
  session
    .0
    .prompt_until_idle(&conversation.0, text, cx)
    .await?;
  Ok(())
}

/// # Errors
pub async fn prompt_answer(
  session: &EukheSession,
  conversation: &Conversation,
  text: &str,
  cx: &Context,
) -> SessionResult<String> {
  session.0.prompt_answer(&conversation.0, text, cx).await
}

/// # Errors
pub async fn available_models(models: &Models) -> anyhow::Result<Vec<Model>> {
  models
    .get_available(None, eukhe_ai::auth::AuthOperationOptions::default())
    .await
    .map_err(|error| anyhow::anyhow!("list the available models: {error}"))
}

/// # Errors
pub async fn watch(
  session: &EukheSession,
  conversation: &Conversation,
  cx: &Context,
) -> anyhow::Result<Events> {
  let stream = session.0.watch_events(&conversation.0, cx).await?;
  let (sender, batches) = mpsc::unbounded_channel();
  stream.start(Arc::new(move |batch, _cx| {
    let _ = sender.send(batch);
    futures::future::ready(Ok(())).boxed()
  }))?;
  Ok(Events { stream, batches })
}

/// # Errors
pub async fn set_budget(
  session: &EukheSession,
  limits: impl Into<RunLimits>,
  scope: BudgetScope,
  cx: &Context,
) -> anyhow::Result<BudgetReport> {
  session.0.set_budget(limits.into(), scope, cx).await
}

/// # Errors
pub async fn add_budget(
  session: &EukheSession,
  amounts: BudgetAmounts,
) -> anyhow::Result<BudgetReport> {
  sdk::add_budget(&session.0, amounts).await
}

/// # Errors
pub async fn budget_report(session: &EukheSession) -> anyhow::Result<Option<BudgetReport>> {
  sdk::budget_report(&session.0).await
}

/// # Errors
pub async fn audit_budget(session: &EukheSession) -> anyhow::Result<BudgetAudit> {
  sdk::audit_budget(&session.0).await
}

#[must_use]
pub fn watch_budget(session: &EukheSession) -> tokio::sync::watch::Receiver<Option<BudgetReport>> {
  sdk::watch_budget(&session.0)
}

#[must_use]
pub fn watch_plan_notices(session: &EukheSession) -> tokio::sync::broadcast::Receiver<PlanNotice> {
  sdk::watch_plan_notices(&session.0)
}

/// # Errors
pub async fn unknown_effects(
  session: &EukheSession,
  conversation: &Conversation,
  cx: &Context,
) -> anyhow::Result<Vec<UnknownEffect>> {
  sdk::unknown_effects(&session.0, &conversation.0, cx).await
}

/// # Errors
pub async fn resolve_unknown_effect(
  session: &EukheSession,
  conversation: &Conversation,
  id: &str,
  resolution: EffectResolution,
  cx: &Context,
) -> anyhow::Result<Option<UnknownEffect>> {
  sdk::resolve_unknown_effect(&session.0, &conversation.0, id, resolution, cx).await
}

/// # Errors
pub fn watch_unknown_effects(
  session: &EukheSession,
  conversation: &Conversation,
  cx: &Context,
) -> anyhow::Result<UnknownEffectUpdates> {
  sdk::watch_unknown_effects(&session.0, &conversation.0, cx)
}

/// # Errors
pub async fn ran_effects(session: &EukheSession, cx: &Context) -> anyhow::Result<Vec<RanEffect>> {
  sdk::ran_effects(&session.0, cx).await
}

/// # Errors
pub fn watch_ran_effects(session: &EukheSession, cx: &Context) -> anyhow::Result<RanEffectUpdates> {
  sdk::watch_ran_effects(&session.0, cx)
}

/// # Errors
pub async fn undo_turn(session: &EukheSession, cx: &Context) -> Result<UndoReply, UndoError> {
  undo::undo_turn(&session.0, cx).await
}

/// # Errors
pub async fn turn_diff(
  session: &EukheSession,
  scope: DiffScope,
) -> Result<TurnDiffReply, UndoError> {
  undo::turn_diff(&session.0, scope).await
}

pub struct Events {
  stream: sdk::AgentEventStream,
  batches: mpsc::UnboundedReceiver<AgentEventBatch>,
}

impl Events {
  #[must_use]
  pub fn snapshot(&self) -> &SnapshotEvent {
    self.stream.snapshot()
  }

  pub async fn next(&mut self) -> Option<AgentEventBatch> {
    self.batches.recv().await
  }

  pub fn try_next(&mut self) -> Option<AgentEventBatch> {
    self.batches.try_recv().ok()
  }

  pub async fn delivered(&self) {
    self.stream.delivered().await;
  }

  pub async fn stop(&self) {
    self.stream.stop().await;
  }
}

impl Drop for Events {
  fn drop(&mut self) {
    drop(self.stream.stop());
  }
}
