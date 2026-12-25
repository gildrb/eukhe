use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::types::{LatestFork, SubmissionId, TaskId};
use eukhe_types::loop_mode::{LoopLimit, LoopPhase, LoopState};
use serde::{Deserialize, Serialize};

use crate::durable::{v1_doc, Checkpoint};

pub static LOOP_MODE_DOC: ConversationDoc<LoopDoc> =
  v1_doc(LOOP_DOC_KIND, LatestFork::Initial, Checkpoint::Always);

pub(crate) const LOOP_DOC_KIND: &str = "eukhe.loop";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LoopDoc {
  pub state: LoopState,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub loop_id: Option<String>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub limit: Option<LoopLimit>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub started_at_ms: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub message: Option<String>,
  #[serde(rename = "yield", skip_serializing_if = "Option::is_none")]
  pub yield_record: Option<LoopYield>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub adopted: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub waiting_after: Option<SubmissionId>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub waiting_since_ms: Option<u64>,
  pub held: bool,
  pub resends: u64,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub check_output: Option<String>,
}

impl LoopDoc {
  pub(super) fn waiting_for_prompt(&self) -> bool {
    matches!(self.state.phase, LoopPhase::Armed | LoopPhase::Paused)
  }

  pub(super) fn pending(&self) -> bool {
    matches!(self.state.phase, LoopPhase::Turn | LoopPhase::Judging)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopYield {
  pub task_id: TaskId,
  pub iteration: u64,
}
