use std::sync::Arc;

use futures::FutureExt;
use tokio::sync::mpsc;

pub use eukhe_ai::models::Models;
pub use eukhe_chord::context;
pub use eukhe_core::acceptance::{
  acceptance_state, set_acceptance, watch_acceptance_updates, AcceptanceUpdates,
};
pub use eukhe_core::budget::{BudgetError, BudgetGate, BudgetScope, RunError, RunStart};
pub use eukhe_core::execution::ran_effects::RunReportSink;
pub use eukhe_core::lifecycle::{
  create_models, EukheSession, ModelRequest, OpenError, SessionConfig, SessionModels,
  SessionStorage,
};
pub use eukhe_core::undo::{turn_diff, undo_turn, UndoError};
pub use eukhe_durable::harness::effects::{
  EffectKind, EffectResolution, RanEffect, RanEffectUpdates, UnknownEffect, UnknownEffectUpdates,
};
pub use eukhe_durable::harness::{
  AgentEvent, AgentEventBatch, AgentEventStream, Conversation, SnapshotEvent,
};
pub use eukhe_types::acceptance::{
  owner_checks, AcceptanceLabel, AcceptanceSeed, AcceptanceState, CheckSpec,
};
pub use eukhe_types::budget;
pub use eukhe_types::daemon::BudgetAudit;
pub use eukhe_types::effects::{ledger_text, run_report_text, RunReport};
pub use eukhe_types::pi_ai::Model;
pub use eukhe_types::undo::{DiffScope, TurnDiffReply, UndoReply};

use budget::{BudgetAmounts, BudgetReport, PlanNotice, RunKind, RunLimits};
use context::Context;

#[must_use]
pub fn new_session_id() -> String {
  uuid::Uuid::now_v7().to_string()
}

/// # Errors
pub async fn open_session(config: SessionConfig, cx: &Context) -> Result<EukheSession, OpenError> {
  let config = SessionConfig {
    run_kind: RunKind::Sdk,
    ..config
  };
  eukhe_core::lifecycle::open_session(config, cx).await
}

async fn ledger<T, E>(
  operation: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> anyhow::Result<T>
where
  T: Send + 'static,
  E: Into<anyhow::Error> + Send + 'static,
{
  tokio::task::spawn_blocking(operation)
    .await?
    .map_err(Into::into)
}

/// # Errors
pub async fn prompt(
  session: &EukheSession,
  conversation: &Conversation,
  text: &str,
  cx: &Context,
) -> anyhow::Result<()> {
  session.prompt_until_idle(conversation, text, cx).await?;
  Ok(())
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
  let stream = session.watch_events(conversation, cx).await?;
  let (sender, batches) = mpsc::unbounded_channel();
  stream.start(Arc::new(move |batch, _cx| {
    let _ = sender.send(batch);
    futures::future::ready(Ok(())).boxed()
  }))?;
  Ok(Events { stream, batches })
}

/// # Errors
pub async fn unknown_effects(
  session: &EukheSession,
  conversation: &Conversation,
  cx: &Context,
) -> anyhow::Result<Vec<UnknownEffect>> {
  let id = session.conversation_id(conversation)?;
  Ok(eukhe_durable::harness::effects::read_unknown_effects(session.harness(), id, cx).await?)
}

/// # Errors
pub async fn resolve_unknown_effect(
  session: &EukheSession,
  conversation: &Conversation,
  id: &str,
  resolution: EffectResolution,
  cx: &Context,
) -> anyhow::Result<Option<UnknownEffect>> {
  let conversation_id = session.conversation_id(conversation)?;
  let id = id.to_owned();
  Ok(
    session
      .harness()
      .commit(
        move |tx| async move {
          eukhe_durable::harness::effects::resolve_unknown(&tx, conversation_id, &id, resolution)
            .await
        },
        cx,
      )
      .await?,
  )
}

/// # Errors
pub fn watch_unknown_effects(
  session: &EukheSession,
  conversation: &Conversation,
  cx: &Context,
) -> anyhow::Result<UnknownEffectUpdates> {
  Ok(eukhe_durable::harness::effects::watch_unknown_effects(
    session.harness(),
    session.conversation_id(conversation)?,
    cx,
  )?)
}

/// # Errors
pub async fn ran_effects(session: &EukheSession, cx: &Context) -> anyhow::Result<Vec<RanEffect>> {
  Ok(
    eukhe_durable::harness::effects::read_ran_effects(session.harness(), session.main().id(), cx)
      .await?,
  )
}

/// # Errors
pub fn watch_ran_effects(session: &EukheSession, cx: &Context) -> anyhow::Result<RanEffectUpdates> {
  Ok(eukhe_durable::harness::effects::watch_ran_effects(
    session.harness(),
    session.main().id(),
    cx,
  )?)
}

/// # Errors
pub async fn set_budget(
  session: &EukheSession,
  limits: impl Into<RunLimits>,
  scope: BudgetScope,
  cx: &Context,
) -> anyhow::Result<BudgetReport> {
  session.set_budget(limits.into(), scope, cx).await
}

/// # Errors
pub async fn add_budget(
  session: &EukheSession,
  amounts: BudgetAmounts,
) -> anyhow::Result<BudgetReport> {
  let gate = session.budget();
  ledger(move || gate.add(amounts)).await
}

/// # Errors
pub async fn budget_report(session: &EukheSession) -> anyhow::Result<Option<BudgetReport>> {
  let gate = session.budget();
  Ok(tokio::task::spawn_blocking(move || gate.report()).await?)
}

#[must_use]
pub fn watch_budget(session: &EukheSession) -> tokio::sync::watch::Receiver<Option<BudgetReport>> {
  session.budget().watch()
}

#[must_use]
pub fn watch_plan_notices(session: &EukheSession) -> tokio::sync::broadcast::Receiver<PlanNotice> {
  session.budget().plan_notices()
}

/// # Errors
pub async fn audit_budget(session: &EukheSession) -> anyhow::Result<BudgetAudit> {
  let gate = session.budget();
  let audit = ledger(move || gate.audit()).await?;
  Ok(BudgetAudit {
    records: audit.records,
    settled: audit.settled,
    spent: audit.spent,
    exact: audit.exact(),
    first_mismatch: audit.first_mismatch,
  })
}

pub struct Events {
  stream: AgentEventStream,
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
