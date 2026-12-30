use eukhe_chord::context::Context;
use eukhe_durable::harness::effects;
pub use eukhe_durable::harness::effects::{
  EffectKind, EffectResolution, RanEffect, RanEffectUpdates, UnknownEffect, UnknownEffectUpdates,
};
pub use eukhe_durable::harness::{
  AgentEvent, AgentEventBatch, AgentEventStream, Conversation, SnapshotEvent,
};
pub use eukhe_durable::session::{SessionError, SessionResult};
pub use eukhe_durable::types::ConversationId;
use eukhe_types::acceptance::{AcceptanceState, CheckSpec};
use eukhe_types::budget::{BudgetAmounts, BudgetReport, PlanNotice};
use eukhe_types::daemon::BudgetAudit;

use super::EukheSession;
use crate::acceptance::{self, AcceptanceUpdates};

impl EukheSession {
  /// # Errors
  pub async fn acceptance_state(
    &self,
    conversation: &Conversation,
    cx: &Context,
  ) -> SessionResult<AcceptanceState> {
    acceptance::acceptance_state(self.harness(), self.conversation_id(conversation)?, cx).await
  }

  /// # Errors
  pub async fn acceptance_report(
    &self,
    conversation: &Conversation,
    base: u64,
    cx: &Context,
  ) -> SessionResult<acceptance::AcceptanceReport> {
    acceptance::acceptance_report(
      self.harness(),
      self.conversation_id(conversation)?,
      base,
      cx,
    )
    .await
  }

  /// # Errors
  pub async fn set_acceptance(
    &self,
    conversation: &Conversation,
    specs: Vec<CheckSpec>,
    max_returns: Option<u64>,
    cx: &Context,
  ) -> SessionResult<AcceptanceState> {
    acceptance::set_acceptance(
      self.harness(),
      self.conversation_id(conversation)?,
      specs,
      max_returns,
      &self.deps().cwd,
      cx,
    )
    .await
  }

  /// # Errors
  pub fn watch_acceptance_updates(
    &self,
    conversation: &Conversation,
    cx: &Context,
  ) -> SessionResult<AcceptanceUpdates> {
    acceptance::watch_acceptance_updates(self.harness(), self.conversation_id(conversation)?, cx)
  }
}

/// # Errors
pub async fn unknown_effects(
  session: &EukheSession,
  conversation: &Conversation,
  cx: &Context,
) -> anyhow::Result<Vec<UnknownEffect>> {
  let id = session.conversation_id(conversation)?;
  Ok(effects::read_unknown_effects(session.harness(), id, cx).await?)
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
          effects::resolve_unknown(&tx, conversation_id, &id, resolution).await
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
  Ok(effects::watch_unknown_effects(
    session.harness(),
    session.conversation_id(conversation)?,
    cx,
  )?)
}

/// # Errors
pub async fn ran_effects(session: &EukheSession, cx: &Context) -> anyhow::Result<Vec<RanEffect>> {
  Ok(effects::read_ran_effects(session.harness(), session.main().id(), cx).await?)
}

/// # Errors
pub fn watch_ran_effects(session: &EukheSession, cx: &Context) -> anyhow::Result<RanEffectUpdates> {
  Ok(effects::watch_ran_effects(
    session.harness(),
    session.main().id(),
    cx,
  )?)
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
