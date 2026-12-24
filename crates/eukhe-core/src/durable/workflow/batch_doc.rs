use eukhe_bend::rules::agent_tree::Patch;
use eukhe_chord::json::{from_json, to_json};
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::session::{SessionResult, Tx};
use eukhe_durable::types::{ConversationId, LatestFork};
use eukhe_types::pi_ai::IndexMap;
use serde::{Deserialize, Serialize};

use super::batch::{plan, wave, Batch, BatchRefusal, Outcome, Wave};
use super::tree::Facts;
use crate::durable::{v1_doc, Checkpoint};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Batches {
  pub(crate) batches: IndexMap<String, Batch>,
}

pub(crate) static BATCHES_DOC: ConversationDoc<Batches> = v1_doc(
  "eukhe.workflow.batches",
  LatestFork::Initial,
  Checkpoint::Default,
);

pub(crate) async fn tx_batches(tx: &Tx, conversation_id: ConversationId) -> SessionResult<Batches> {
  let doc = tx.doc(&BATCHES_DOC, conversation_id).await?;
  Ok(from_json(&doc.value()?)?)
}

pub(crate) async fn tx_remove_batch(
  tx: &Tx,
  conversation_id: ConversationId,
  key: &str,
) -> SessionResult<()> {
  tx.doc(&BATCHES_DOC, conversation_id)
    .await?
    .child("batches")?
    .delete(key.to_owned())?;
  Ok(())
}

pub(crate) async fn tx_put_batch(
  tx: &Tx,
  conversation_id: ConversationId,
  key: &str,
  batch: &Batch,
) -> SessionResult<()> {
  tx.doc(&BATCHES_DOC, conversation_id)
    .await?
    .child("batches")?
    .set(key.to_owned(), to_json(batch)?)?;
  Ok(())
}

impl Batches {
  fn running(&self) -> Vec<&Batch> {
    self
      .batches
      .values()
      .filter(|batch| !batch.settled())
      .collect()
  }

  /// # Errors
  pub(crate) fn admit(
    &self,
    facts: &Facts,
    agents: &[(u32, Vec<String>)],
  ) -> Result<Batch, BatchRefusal> {
    plan(
      facts.room.clone(),
      &facts.write_scope,
      &self.running(),
      agents,
      facts.cwd.as_deref(),
    )
  }

  /// # Errors
  pub(crate) fn wave(
    &self,
    facts: &Facts,
    agents: &[(u32, Vec<String>)],
    slots: usize,
  ) -> Result<Wave, BatchRefusal> {
    wave(
      &facts.room,
      &facts.write_scope,
      &self.running(),
      agents,
      slots,
      facts.cwd.as_deref(),
    )
  }
}

pub(crate) async fn tx_end(
  tx: &Tx,
  conversation_id: ConversationId,
  key: &str,
  ordinal: u32,
  outcome: Outcome,
  patch: Patch,
) -> SessionResult<bool> {
  let Some(batch) = tx_batches(tx, conversation_id)
    .await?
    .batches
    .shift_remove(key)
  else {
    return Ok(false);
  };
  let ended = batch.ended(ordinal, outcome, patch);
  tx_put_batch(tx, conversation_id, key, &ended).await?;
  Ok(ended.settled())
}

pub(crate) async fn tx_cancel(
  tx: &Tx,
  conversation_id: ConversationId,
  keys: &[String],
) -> SessionResult<()> {
  let batches = tx_batches(tx, conversation_id).await?;
  for key in keys {
    if let Some(batch) = batches.batches.get(key) {
      if !batch.settled() {
        let cancelled = Batch {
          cancelled: true,
          ..batch.clone()
        };
        tx_put_batch(tx, conversation_id, key, &cancelled).await?;
      }
    }
  }
  Ok(())
}
