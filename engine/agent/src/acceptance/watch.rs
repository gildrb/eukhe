use eukhe_chord::context::Context;
use eukhe_durable::harness::Harness;
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::ConversationId;
use eukhe_types::acceptance::AcceptanceState;

use super::docs::ACCEPTANCE_DOC_KIND;
use super::ops::acceptance_state;
use crate::storage::document_updates::{watch, DocumentUpdates, Snapshot};

pub type AcceptanceUpdates = DocumentUpdates<AcceptanceState>;

impl Snapshot for AcceptanceState {
  const KIND: &'static str = ACCEPTANCE_DOC_KIND;

  async fn read(harness: &Harness, id: ConversationId, cx: &Context) -> SessionResult<Self> {
    acceptance_state(harness, id, cx).await
  }
}

/// # Errors
pub fn watch_acceptance_updates(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<AcceptanceUpdates> {
  watch(harness, conversation_id, cx)
}
