use eukhe_chord::context::Context;
use eukhe_durable::harness::Harness;
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::ConversationId;
use eukhe_types::loop_mode::LoopStatus;

use super::super::document_updates::{watch, DocumentUpdates, Snapshot};
use super::docs::LOOP_DOC_KIND;
use super::loop_status;

/// Changes to one conversation's loop status.
pub type LoopUpdates = DocumentUpdates<LoopStatus>;

impl Snapshot for LoopStatus {
    const KIND: &'static str = LOOP_DOC_KIND;

    async fn read(harness: &Harness, id: ConversationId, cx: &Context) -> SessionResult<Self> {
        loop_status(harness, id, cx).await
    }
}

/// Watch the loop of `conversation_id`: the current status first, then
/// every change. Cancelling `cx` ends the stream.
///
/// # Errors
///
/// The Session is closed.
pub fn watch_loop_updates(
    harness: &Harness,
    conversation_id: ConversationId,
    cx: &Context,
) -> SessionResult<LoopUpdates> {
    watch(harness, conversation_id, cx)
}
