//! The session's runtime RLM depth bound (`set_rlm_max_depth`): kept in the
//! `eukhe.rlm.max-depth` conversation document so the bound a user set
//! survives a restart.

use crate::durable::autonomous::{conversation_of, read_doc};
use crate::durable::{v1_doc, Checkpoint};
use eukhe_chord::context::Context;
use eukhe_chord::json::to_json;
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::harness::Harness;
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{ConversationId, DocumentReader, LatestFork};
use serde::{Deserialize, Serialize};

/// The override of one conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MaxDepthState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) max_depth: Option<u32>,
}

pub(crate) static MAX_DEPTH_DOC: ConversationDoc<MaxDepthState> = v1_doc(
    "eukhe.rlm.max-depth",
    // A fork starts from the session's configured bound.
    LatestFork::Initial,
    Checkpoint::Default,
);

/// The runtime depth bound of `conversation_id`, when one was set.
///
/// # Errors
///
/// Document read failures.
pub async fn read_max_depth_override(
    reader: &(impl DocumentReader + ?Sized),
    conversation_id: ConversationId,
    cx: &Context,
) -> SessionResult<Option<u32>> {
    Ok(read_doc(reader, &MAX_DEPTH_DOC, conversation_id, cx)
        .await?
        .and_then(|state| state.max_depth))
}

/// Set (or, with `None`, clear) the runtime depth bound of
/// `conversation_id` in its own commit.
///
/// # Errors
///
/// A missing conversation or a failed commit.
pub async fn set_max_depth_override(
    harness: &Harness,
    conversation_id: ConversationId,
    max_depth: Option<u32>,
    cx: &Context,
) -> SessionResult<()> {
    let conversation = conversation_of(harness, conversation_id, cx).await?;
    conversation
        .commit(
            move |tx| async move {
                let draft = tx.doc(&MAX_DEPTH_DOC, conversation_id).await?;
                match max_depth {
                    Some(max_depth) => draft.set("maxDepth", to_json(&max_depth)?)?,
                    None => draft.delete("maxDepth")?,
                }
                Ok(())
            },
            cx,
        )
        .await
}
