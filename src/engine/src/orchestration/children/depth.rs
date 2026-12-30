use crate::orchestration::autonomous::{conversation_of, read_doc};
use crate::storage::{v1_doc, Checkpoint};
use eukhe_chord::context::Context;
use eukhe_chord::json::to_json;
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::harness::Harness;
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{ConversationId, DocumentReader, LatestFork};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MaxDepthState {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) max_depth: Option<u32>,
}

pub(crate) static MAX_DEPTH_DOC: ConversationDoc<MaxDepthState> = v1_doc(
  "eukhe.rlm.max-depth",
  LatestFork::Initial,
  Checkpoint::Default,
);

/// # Errors
pub async fn read_max_depth_override(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Option<u32>> {
  Ok(
    read_doc(reader, &MAX_DEPTH_DOC, conversation_id, cx)
      .await?
      .and_then(|state| state.max_depth),
  )
}

/// # Errors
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
        if let Some(max_depth) = max_depth {
          draft.set("maxDepth", to_json(&max_depth)?)?;
        } else {
          draft.delete("maxDepth")?;
        }
        Ok(())
      },
      cx,
    )
    .await
}
