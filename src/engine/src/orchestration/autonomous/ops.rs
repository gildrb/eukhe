use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_durable::harness::{Conversation, Harness, InboxItem, InboxState, INBOX_DOC, LIVE_DOC};
use eukhe_durable::session::{SessionError, SessionResult, Tx};
use eukhe_durable::types::{ConversationId, DocumentReader, SubmissionId};
use eukhe_types::budget::BudgetReport;

use super::docs::{open_doc, read_doc};
use crate::budget::BudgetGate;
use crate::orchestration::children::has_unsettled_children;
use crate::orchestration::workflow::unsettled_runs;

/// # Errors
pub async fn budget_report(budget: &Arc<BudgetGate>) -> SessionResult<Option<BudgetReport>> {
  let gate = Arc::clone(budget);
  tokio::task::spawn_blocking(move || gate.report())
    .await
    .map_err(SessionError::other)
}

/// # Errors
pub(crate) async fn conversation_of(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Conversation> {
  harness
    .conversation(conversation_id, cx)
    .await?
    .ok_or_else(|| SessionError::error(format!("Conversation {conversation_id} does not exist")))
}

/// # Errors
pub(crate) async fn user_input_queued(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<bool> {
  let inbox: InboxState = read_doc(reader, &INBOX_DOC, conversation_id, cx)
    .await?
    .unwrap_or_default();
  Ok(has_input(&inbox))
}

pub(crate) async fn input_queued_at_commit(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<bool> {
  let (_, inbox) = open_doc(tx, &INBOX_DOC, conversation_id).await?;
  Ok(has_input(&inbox))
}

fn has_input(inbox: &InboxState) -> bool {
  inbox.items.iter().any(|item| match item {
    InboxItem::Steer { .. } | InboxItem::FollowUp { .. } => true,
    InboxItem::Write { .. } => false,
  })
}

pub(crate) async fn continuation_held(
  reader: &impl DocumentReader,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<bool> {
  Ok(
    user_input_queued(reader, conversation_id, cx).await?
      || has_unsettled_children(reader, conversation_id, cx).await?
      || unsettled_runs(reader, conversation_id, cx).await?.count > 0,
  )
}

pub(crate) async fn run_input(
  reader: &impl DocumentReader,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Option<SubmissionId>> {
  Ok(
    read_doc(reader, &LIVE_DOC, conversation_id, cx)
      .await?
      .and_then(|live| live.run)
      .and_then(|run| run.inputs.first().copied()),
  )
}
