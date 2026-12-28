pub(crate) mod progress;
pub(crate) mod run;

pub use run::CompactionInput;

use eukhe_chord::delta::{Draft, DraftItem, Op};
use eukhe_chord::json::{to_json, JsonObject, JsonValue};
use eukhe_types::pi_ai::{AssistantMessage, JsonObject as PiJsonObject, Usage};
use futures::future::BoxFuture;
use futures::FutureExt;
use serde::{Deserialize, Serialize};

use crate::documents::{ConversationDoc, DocDefinition};
use crate::harness::generation::Replies;
use crate::harness::scheduler::SchedulerOutcome;
use crate::harness::types::{CompactionReason, ToolDiagnostic};
use crate::session::{SessionResult, Tx};
use crate::types::{
  AnyTaskRecord, CheckpointInfo, EntryId, LatestFork, SubmissionId, SubmissionSettlement, TaskId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolSlotStatus {
  Pending,
  Running,
  Done,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSlot {
  pub call_id: String,
  pub name: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub task_id: Option<TaskId>,
  pub status: ToolSlotStatus,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub output: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub dropped_bytes: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub dropped_lines: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<JsonValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub diagnostics: Option<Vec<ToolDiagnostic>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub entry: Option<EntryId>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotProgress {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub output: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub dropped_bytes: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub dropped_lines: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<JsonValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub diagnostics: Option<Vec<ToolDiagnostic>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub usage: Option<Usage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NestedToolSlot {
  pub call_id: String,
  pub name: String,
  pub status: ToolSlotStatus,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub output: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub dropped_bytes: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub dropped_lines: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<JsonValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub diagnostics: Option<Vec<ToolDiagnostic>>,
  pub parent_call_id: String,
  pub parent_task_id: TaskId,
  pub task_id: TaskId,
  pub arguments: PiJsonObject,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub summary: Option<NestedToolSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NestedToolSummary {
  pub is_error: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub duration_ms: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub usage: Option<Usage>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveRetry {
  pub at: f64,
  pub error: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionStatus {
  pub task_id: TaskId,
  pub reason: CompactionReason,
  pub blocking: bool,
  pub attempt: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub retry: Option<LiveRetry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveRun {
  pub task_id: TaskId,
  pub inputs: Vec<SubmissionId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub replies: Option<Replies>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveDeferred {
  pub poll_at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveGeneration {
  pub attempt: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub message: Option<AssistantMessage>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub retry: Option<LiveRetry>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub deferred: Option<LiveDeferred>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LiveState {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub run: Option<LiveRun>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub generation: Option<LiveGeneration>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tools: Option<Vec<ToolSlot>>,
  #[serde(
    default,
    rename = "nestedTools",
    skip_serializing_if = "Option::is_none"
  )]
  pub nested_tools: Option<Vec<NestedToolSlot>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub compactions: Option<Vec<CompactionStatus>>,
}

fn live_checkpoint_when(value: &JsonObject, _ops: &[Op], _info: CheckpointInfo) -> bool {
  let running = |key: &str| {
    value
      .get(key)
      .and_then(JsonValue::as_array)
      .unwrap_or_default()
      .iter()
      .any(|slot| slot.get("status").and_then(JsonValue::as_str) == Some("running"))
  };
  value.get("generation").is_none() && !running("tools") && !running("nestedTools")
}

/// The `pi.live` document token (TS `LiveDoc`).
pub static LIVE_DOC: ConversationDoc<LiveState> = if let Ok(token) = ConversationDoc::define(
  DocDefinition {
    kind: "pi.live",
    version: 1,
    initial: LiveState::default,
    migrate: None,
    checkpoint_when: Some(live_checkpoint_when),
  },
  LatestFork::Initial,
) {
  token
} else {
  panic!("invalid pi.live definition")
};

const RUN_TASK_KINDS: [&str; 1] = ["pi.generation"];
const TOOL_TASK_KIND: &str = "pi.tool";
const COMPACTION_TASK_KIND: &str = "pi.compaction";

pub(crate) fn child_draft(draft: &Draft, key: &str) -> SessionResult<Option<Draft>> {
  Ok(draft.get(key)?.and_then(DraftItem::into_draft))
}

fn task_id_of(draft: &Draft) -> SessionResult<Option<TaskId>> {
  let Some(DraftItem::Value(value)) = draft.get("taskId")? else {
    return Ok(None);
  };
  Ok(value.as_u64().map(TaskId::from_number))
}

/// # Errors
pub fn run_task_id(live: &Draft) -> SessionResult<Option<TaskId>> {
  if let Some(run) = child_draft(live, "run")? {
    task_id_of(&run)
  } else {
    Ok(None)
  }
}

/// # Errors
pub fn end_run(
  tx: &Tx,
  live: &Draft,
  task_id: TaskId,
  settlement: &SubmissionSettlement,
) -> SessionResult<()> {
  if let Some(run) = child_draft(live, "run")? {
    if task_id_of(&run)? == Some(task_id) {
      let inputs = run.child("inputs")?.value()?;
      for id in inputs
        .as_array()
        .unwrap_or_default()
        .iter()
        .filter_map(JsonValue::as_u64)
      {
        tx.settle_submission(SubmissionId::from_number(id), settlement.clone())?;
      }
      live.delete("run")?;
    }
  }
  for key in ["generation", "tools", "nestedTools"] {
    live.delete(key)?;
  }
  Ok(())
}

/// # Errors
pub fn add_compaction_status(live: &Draft, status: &CompactionStatus) -> SessionResult<()> {
  if live.get("compactions")?.is_none() {
    live.set("compactions", JsonValue::array())?;
  }
  live.child("compactions")?.push([to_json(status)?])?;
  Ok(())
}

fn find_by_task(items: &Draft, task_id: TaskId) -> SessionResult<Option<(usize, Draft)>> {
  for index in 0..items.len()? {
    let item = items.child(index)?;
    if task_id_of(&item)? == Some(task_id) {
      return Ok(Some((index, item)));
    }
  }
  Ok(None)
}

fn listed_task(live: &Draft, key: &str, task_id: TaskId) -> SessionResult<Option<Draft>> {
  let Some(items) = child_draft(live, key)? else {
    return Ok(None);
  };
  Ok(find_by_task(&items, task_id)?.map(|(_, item)| item))
}

fn remove_items(
  live: &Draft,
  key: &str,
  items: &Draft,
  indices: impl IntoIterator<Item = usize>,
) -> SessionResult<()> {
  for index in indices {
    items.splice(
      i64::try_from(index).unwrap_or(i64::MAX),
      1,
      Vec::<JsonValue>::new(),
    )?;
  }
  if items.is_empty()? {
    live.delete(key)?;
  }
  Ok(())
}

/// # Errors
pub fn compaction_status(live: &Draft, task_id: TaskId) -> SessionResult<Option<Draft>> {
  listed_task(live, "compactions", task_id)
}

/// # Errors
pub fn remove_compaction_status(live: &Draft, task_id: TaskId) -> SessionResult<()> {
  let Some(statuses) = child_draft(live, "compactions")? else {
    return Ok(());
  };
  let index = find_by_task(&statuses, task_id)?.map(|(index, _)| index);
  remove_items(live, "compactions", &statuses, index)
}

/// # Errors
pub fn tool_slot(live: &Draft, task_id: TaskId) -> SessionResult<Option<Draft>> {
  if let Some(slot) = listed_task(live, "tools", task_id)? {
    return Ok(Some(slot));
  }
  let Some(nested) = child_draft(live, "nestedTools")? else {
    return Ok(None);
  };
  let (mut low, mut high) = (0, nested.len()?);
  while low < high {
    let middle = low + (high - low) / 2;
    let candidate = nested.child(middle)?;
    let Some(id) = task_id_of(&candidate)? else {
      high = middle;
      continue;
    };
    if id == task_id {
      return Ok(Some(candidate));
    }
    if id < task_id {
      low = middle + 1;
    } else {
      high = middle;
    }
  }
  Ok(None)
}

/// # Errors
pub fn finish_slot(slot: &Draft) -> SessionResult<()> {
  slot.set("status", "done")?;
  clear_progress(slot)
}

/// # Errors
pub fn remove_nested_slots(live: &Draft, task_id: TaskId) -> SessionResult<()> {
  let Some(nested) = child_draft(live, "nestedTools")? else {
    return Ok(());
  };
  let slots = nested.value()?;
  let slots = slots.as_array().unwrap_or_default();
  let id_at = |slot: &JsonValue, key: &str| slot.get(key).and_then(JsonValue::as_u64);
  let mut removed = std::collections::HashSet::from([task_id.get()]);
  let is_child = |slot: &JsonValue, parents: &std::collections::HashSet<u64>| {
    id_at(slot, "parentTaskId").is_some_and(|parent| parents.contains(&parent))
  };
  for slot in slots {
    if is_child(slot, &removed) {
      if let Some(id) = id_at(slot, "taskId") {
        removed.insert(id);
      }
    }
  }
  let indices = slots
    .iter()
    .enumerate()
    .rev()
    .filter_map(|(index, slot)| is_child(slot, &removed).then_some(index));
  remove_items(live, "nestedTools", &nested, indices)
}

/// # Errors
pub fn clear_progress(slot: &Draft) -> SessionResult<()> {
  for key in [
    "output",
    "droppedBytes",
    "droppedLines",
    "details",
    "diagnostics",
  ] {
    slot.delete(key)?;
  }
  Ok(())
}

pub fn settle_scheduler_outcome(
  tx: Tx,
  record: AnyTaskRecord,
  outcome: SchedulerOutcome,
) -> BoxFuture<'static, SessionResult<()>> {
  async move {
    if record.kind == TOOL_TASK_KIND {
      let live = tx.doc(&LIVE_DOC, record.conversation_id).await?;
      if let Some(slot) = tool_slot(&live, record.id)? {
        finish_slot(&slot)?;
      }
      return remove_nested_slots(&live, record.id);
    }
    if record.kind == COMPACTION_TASK_KIND {
      let live = tx.doc(&LIVE_DOC, record.conversation_id).await?;
      return remove_compaction_status(&live, record.id);
    }
    if !RUN_TASK_KINDS.contains(&record.kind.as_str()) {
      return Ok(());
    }
    let live = tx.doc(&LIVE_DOC, record.conversation_id).await?;
    if run_task_id(&live)? != Some(record.id) {
      return Ok(());
    }
    run::convert_partial(&tx, &live, record.conversation_id).await?;
    let settlement = match &outcome {
      SchedulerOutcome::Faulted { error } => SubmissionSettlement::Unanswered {
        reason: "faulted".to_owned(),
        detail: Some(JsonValue::from(error.message.as_str())),
      },
      SchedulerOutcome::Orphaned { reason } => SubmissionSettlement::Unanswered {
        reason: reason.clone(),
        detail: None,
      },
    };
    end_run(&tx, &live, record.id, &settlement)
  }
  .boxed()
}
