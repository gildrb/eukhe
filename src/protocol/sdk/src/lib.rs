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
pub use eukhe_core::session::sdk::{
  add_budget, audit_budget, budget_report, ran_effects, resolve_unknown_effect, unknown_effects,
  watch_budget, watch_plan_notices, watch_ran_effects, watch_unknown_effects, AgentEvent,
  AgentEventBatch, AgentEventStream, Conversation, EffectKind, EffectResolution, RanEffect,
  RanEffectUpdates, SnapshotEvent, UnknownEffect, UnknownEffectUpdates,
};
pub use eukhe_core::session::{
  create_models, EukheSession, ModelRequest, OpenError, SessionConfig, SessionModels,
  SessionStorage,
};
pub use eukhe_core::storage::undo::{turn_diff, undo_turn, UndoError};
pub use eukhe_types::acceptance::{
  owner_checks, AcceptanceLabel, AcceptanceSeed, AcceptanceState, CheckSpec,
};
pub use eukhe_types::budget;
pub use eukhe_types::daemon::BudgetAudit;
pub use eukhe_types::effects::{ledger_text, run_report_text, RunReport};
pub use eukhe_types::pi_ai::Model;
pub use eukhe_types::undo::{DiffScope, TurnDiffReply, UndoReply};

use budget::{BudgetReport, RunKind, RunLimits};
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
  eukhe_core::session::open_session(config, cx).await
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
pub async fn set_budget(
  session: &EukheSession,
  limits: impl Into<RunLimits>,
  scope: BudgetScope,
  cx: &Context,
) -> anyhow::Result<BudgetReport> {
  session.set_budget(limits.into(), scope, cx).await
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
