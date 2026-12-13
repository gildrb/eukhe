//! Shared reads of the autonomous extension, the acceptance verifier, the
//! loop mode and the Director stack.

use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_durable::harness::{Conversation, Harness, InboxItem, InboxState, INBOX_DOC, LIVE_DOC};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{ConversationId, DocumentReader, SubmissionId};
use eukhe_types::budget::BudgetReport;

use super::docs::read_doc;
use crate::durable::budget::BudgetGate;
use crate::durable::children::has_unsettled_children;
use crate::durable::workflow::unsettled_runs;

/// The session budget's report (`None`: no budget), read on a blocking
/// thread.
///
/// # Errors
///
/// The read did not finish (the runtime is shutting down).
pub async fn budget_report(budget: &Arc<BudgetGate>) -> SessionResult<Option<BudgetReport>> {
    let gate = Arc::clone(budget);
    tokio::task::spawn_blocking(move || gate.report())
        .await
        .map_err(SessionError::other)
}

/// The conversation `conversation_id` of `harness`.
///
/// # Errors
///
/// Read failures, or no such conversation.
pub(crate) async fn conversation_of(
    harness: &Harness,
    conversation_id: ConversationId,
    cx: &Context,
) -> SessionResult<Conversation> {
    harness
        .conversation(conversation_id, cx)
        .await?
        .ok_or_else(|| {
            SessionError::error(format!("Conversation {conversation_id} does not exist"))
        })
}

/// Whether queued user input owns the next boundary (old
/// `session_input_queued`).
///
/// # Errors
///
/// Read failures.
pub(crate) async fn user_input_queued(
    reader: &(impl DocumentReader + ?Sized),
    conversation_id: ConversationId,
    cx: &Context,
) -> SessionResult<bool> {
    let inbox: InboxState = read_doc(reader, &INBOX_DOC, conversation_id, cx)
        .await?
        .unwrap_or_default();
    Ok(inbox.items.iter().any(|item| match item {
        InboxItem::Steer { .. } | InboxItem::FollowUp { .. } => true,
        InboxItem::Write { .. } => false,
    }))
}

/// Queued input owns the next boundary; children and workflow runs hold it
/// until their report. Stop reading as soon as the boundary is taken.
pub(crate) async fn continuation_held(
    reader: &impl DocumentReader,
    conversation_id: ConversationId,
    cx: &Context,
) -> SessionResult<bool> {
    Ok(user_input_queued(reader, conversation_id, cx).await?
        || has_unsettled_children(reader, conversation_id, cx).await?
        || unsettled_runs(reader, conversation_id, cx).await?.count > 0)
}

/// The first input identifies a run for both Director progress checks.
pub(crate) async fn run_input(
    reader: &impl DocumentReader,
    conversation_id: ConversationId,
    cx: &Context,
) -> SessionResult<Option<SubmissionId>> {
    Ok(read_doc(reader, &LIVE_DOC, conversation_id, cx)
        .await?
        .and_then(|live| live.run)
        .and_then(|run| run.inputs.first().copied()))
}
