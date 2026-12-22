//! The children registry: the `eukhe.rlm.children` conversation document
//! (one row per `eukhe.rlm.child` task, keyed by task id), selector
//! resolution, and child-usage attribution into the parent's `pi.usage`
//! plus the `eukhe.child-usage-attributed` rows that name the spawning
//! assistant row.

use super::host::{RlmChildHandback, RlmChildIdentity, RlmChildVerdict};
use super::work_list::Stopped;
use crate::child_workspace::CheckRun;
use crate::durable::autonomous::read_doc;
use crate::durable::observe::rlm_usage::{
  attributed_aggregate, attribution_draft, entry_assistant_usage, CHILD_USAGE_ATTRIBUTED_KIND,
};
use crate::durable::{v1_doc, Checkpoint};
use eukhe_chord::context::Context;
use eukhe_chord::delta::Draft;
use eukhe_chord::json::{from_json, to_json, JsonValue};
use eukhe_durable::documents::{ConversationDoc, ConversationDocFamily, DocFamilyDefinition};
use eukhe_durable::harness::usage::{record_usage, UsageBucket};
use eukhe_durable::harness::Harness;
use eukhe_durable::session::{SessionError, SessionResult, Tx};
use eukhe_durable::types::{
  ConversationId, DocumentReader, DocumentReaderExt, EntryId, EntryQuery, LatestFork, SubmissionId,
  TaskId,
};
use eukhe_types::input_origin::ChildFailure;
use eukhe_types::pi_ai::{IndexMap, Usage, UsageCost};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The `pi.usage` tools-bucket key child spend is attributed under: the
/// parent's billable totals include every child's spend; the per-child split
/// lives in the child's registry row.
pub(crate) const CHILD_USAGE_KEY: &str = "eukhe.rlm.child";

/// Children of one conversation, in spawn order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct ChildrenState {
  /// Rows keyed by the child task id (decimal string).
  pub(crate) children: IndexMap<String, ChildRow>,
}

impl ChildrenState {
  pub(super) fn live(&self) -> impl Iterator<Item = &ChildRow> + Clone {
    self.children.values().filter(|row| !row.is_deleted())
  }

  /// An unsettled task can still owe a report even after deletion.
  fn unsettled(&self) -> impl Iterator<Item = &ChildRow> {
    self.children.values().filter(|row| !row.settled)
  }

  pub(super) fn select(&self, target: &str, kind: &str) -> anyhow::Result<Option<&ChildRow>> {
    resolve(self.live(), target).selected(target, kind)
  }
}

/// Run status of a child.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ChildStatus {
  /// Admitted; the host has not created the session yet.
  Spawning,
  Running,
  Done,
  /// The run answered with items of its work list left
  /// ([`ChildRow::stopped`]).
  Stopped,
  Error,
  Cancelled,
}

impl ChildStatus {
  /// Whether the run reached its verdict (TS `run.status` past running).
  pub(crate) fn is_terminal(self) -> bool {
    match self {
      Self::Spawning | Self::Running => false,
      Self::Done | Self::Stopped | Self::Error | Self::Cancelled => true,
    }
  }

  /// `rlm.collect` status: `queued` | `running` | `done` | `stopped` |
  /// `error` | `cancelled`.
  pub(crate) fn collect_status(self) -> &'static str {
    match self {
      Self::Spawning => "queued",
      Self::Running => "running",
      Self::Done => "done",
      Self::Stopped => "stopped",
      Self::Error => "error",
      Self::Cancelled => "cancelled",
    }
  }

  /// `rlm.list_subagents` status: `running` | `completed` | `stopped` |
  /// `error` | `cancelled`.
  pub(crate) fn roster_status(self) -> &'static str {
    match self {
      Self::Spawning => "running",
      Self::Done => "completed",
      Self::Running | Self::Stopped | Self::Error | Self::Cancelled => self.collect_status(),
    }
  }
}

/// One child of the conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(
  clippy::struct_excessive_bools,
  reason = "the persisted row's independent flags (replied, settled, read, worker), each its own field on the wire"
)]
pub(crate) struct ChildRow {
  pub(crate) task_id: u64,
  pub(crate) rlm_child_id: String,
  pub(crate) session_id: String,
  pub(crate) session_name: String,
  pub(crate) label: String,
  /// Harness clock at admission (ms).
  pub(crate) started_at: f64,
  pub(crate) status: ChildStatus,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) active_session_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) session_dir: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) model: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) answer_preview: Option<String>,
  /// Terminal error text: the failure, or the cancel/delete reason.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) error: Option<String>,
  /// Why the child's run failed, when it ended in error.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) failure: Option<ChildFailure>,
  #[serde(default)]
  pub(crate) replied_since_task: bool,
  /// Where a delete of this child stands; `None` while not deleted.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) deletion: Option<ChildDeletion>,
  /// The child task owes nothing more: its report, if any, is admitted
  /// to the parent's inbox (the task lives on until the report reaches
  /// the transcript, submitting it again if the inbox withdraws it).
  #[serde(default)]
  pub(crate) settled: bool,
  /// The parent read this settled child's outcome itself (`rlm.collect`
  /// or `rlm.answer` from a cell of its own tool call): the report reached
  /// it, so the report phase withdraws a queued notice and submits none
  /// (`Read` in `bend/child.bend`). A parent that already answered is
  /// never woken for a turn that restates what it read.
  #[serde(default)]
  pub(crate) read: bool,
  /// The report's submission to the parent's inbox while it may be
  /// queued: a read withdraws it.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) report_submission: Option<SubmissionId>,
  /// Child spend already attributed to the parent (cumulative).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) usage: Option<Usage>,
  /// The child's last progress token the watch read
  /// ([`super::RlmChildOutcome::progress`]); this session's own token
  /// adds it, so a parent waiting on a busy child is busy too.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) progress: Option<u64>,
  /// The task that carries this child's report after the child's own
  /// task was aborted owing it; the quiescence barrier waits on it.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) reporter: Option<u64>,
  /// How handing an isolated child's workspace back went; `None` for a
  /// child in the shared workspace or one not yet handed back.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) handback: Option<HandbackOutcome>,
  /// The workflow phase the child serves, when its spawner named one.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) phase: Option<String>,
  /// Legacy full answer embedded by older binaries. Row writes migrate it
  /// to the task-keyed answer document; roster snapshots keep only previews.
  #[serde(default, skip_serializing)]
  pub(crate) answer: Option<String>,
  /// The task that serves this child now, after a re-task
  /// ([`super::assign`]): the latest `eukhe.rlm.child` task started on
  /// the existing child; `None` while the spawn task serves it.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) task: Option<u64>,
  /// A worker of a main session (`sessionShape` `main-worker`): main's
  /// worker tools reach it, and main's summary lists it.
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub(crate) worker: bool,
  /// The child's acceptance, when its parent gave it checks: pending
  /// from the spawn, then the verdict on its final state that its
  /// harness read when its run settled. `None`: the child has no checks.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) acceptance: Option<RlmChildVerdict>,
  /// A writing node that failed or was cancelled: its partial patch over
  /// its units, measured and not applied (its workspace keeps the work).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) patch: Option<eukhe_bend::rules::agent_tree::Patch>,
  /// A child that answered with items of its work list left: each one
  /// and why ([`super::work_list`]).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) stopped: Option<Stopped>,
}

/// The persisted result of handing an isolated child's workspace back. A
/// done hand-back is boxed: it carries the scoped hand-back and its patch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub(crate) enum HandbackOutcome {
  Done { handback: Box<RlmChildHandback> },
  Failed { error: String },
}

impl HandbackOutcome {
  pub(super) fn integrated(&self) -> Option<&RlmChildHandback> {
    match self {
      Self::Done { handback } => Some(handback),
      Self::Failed { .. } => None,
    }
  }

  /// The parent-facing sentence(s) about the hand-back.
  pub(crate) fn text(&self) -> String {
    match self {
      Self::Done { handback } => handback.text(),
      Self::Failed { error } => format!(
        "Workspace hand-back failed: {error}. The child's copy stays in place; nothing was lost."
      ),
    }
  }

  /// The hand-back of a writer integrated before an abort cut its
  /// checks: the record with each check still to run marked not run;
  /// `None` when no check was left to run (or the hand-back failed).
  pub(crate) fn cut_checks(&self) -> Option<RlmChildHandback> {
    let handback = self.integrated()?;
    let pending = |check: &CheckRun| matches!(check, CheckRun::Pending);
    let cut = |check: &CheckRun| match check {
      CheckRun::Pending => CheckRun::NotRun {
        error: CHECKS_CUT.to_owned(),
      },
      CheckRun::None | CheckRun::NotRun { .. } | CheckRun::Ran { .. } => check.clone(),
    };
    (pending(&handback.child_check) || pending(&handback.parent_check)).then(|| RlmChildHandback {
      handback: handback.handback.clone(),
      child_check: cut(&handback.child_check),
      parent_check: cut(&handback.parent_check),
    })
  }
}

/// Why an integrated writer's check did not run.
const CHECKS_CUT: &str = "an abort stopped the checks after the integration";

impl ChildRow {
  pub(super) fn idle(&self) -> bool {
    self.settled && self.status.is_terminal()
  }

  /// Ready to take a new task: its last run ended, its report admission
  /// committed, and it is not being deleted.
  pub(super) fn available(&self) -> bool {
    self.idle() && self.report_submission.is_none() && self.deletion.is_none()
  }

  pub(super) fn unread_result(&self) -> bool {
    self.status.is_terminal() && !self.read
  }

  pub(super) fn mark_deleted(&mut self, reason: &str) {
    self.deletion = Some(ChildDeletion::Deleted);
    self.error.get_or_insert_with(|| reason.to_owned());
  }

  /// The selector set a child answers to: its child id, routing id,
  /// session name, or session id.
  pub(crate) fn matches(&self, target: &str) -> bool {
    self.matches_id(target) || self.session_name == target
  }

  /// The id selectors only (the `rlm.rename` target resolution): a child
  /// handle or full session id, never the name.
  pub(crate) fn matches_id(&self, target: &str) -> bool {
    self.rlm_child_id == target
      || self.active_session_id.as_deref() == Some(target)
      || self.session_id == target
  }

  pub(crate) fn task_id(&self) -> TaskId {
    TaskId::from_number(self.task_id)
  }

  /// The task that serves this child now: an abort, a cancel or a wait
  /// reaches it (the row stays keyed by the spawn task).
  pub(crate) fn live_task(&self) -> TaskId {
    TaskId::from_number(self.task.unwrap_or(self.task_id))
  }

  /// A delete was requested: the task's abort owes the cancelled notice.
  pub(crate) fn delete_requested(&self) -> bool {
    self.deletion.is_some()
  }

  /// Deleted: a tombstone `rlm.collect` answers with a cancelled envelope.
  pub(crate) fn is_deleted(&self) -> bool {
    self.deletion == Some(ChildDeletion::Deleted)
  }
}

/// Progress of a child's delete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ChildDeletion {
  /// The delete aborts the child task; the host teardown follows.
  Requested,
  /// The host tore the child down; the row is a tombstone.
  Deleted,
}

pub(crate) static CHILDREN_DOC: ConversationDoc<ChildrenState> = v1_doc(
  "eukhe.rlm.children",
  // Children belong to the conversation that spawned them; a fork starts
  // without any.
  LatestFork::Initial,
  Checkpoint::Default,
);

/// One full result per serving task, separate from the roster so reading
/// child status does not deserialize or clone all completed results.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ChildAnswer {
  text: String,
}

static CHILD_ANSWER_DOC: ConversationDocFamily<ChildAnswer, ChildAnswer> =
  match ConversationDocFamily::define(
    DocFamilyDefinition {
      kind: "eukhe.rlm.child-answer",
      version: 1,
      initial: |seed| seed,
      migrate: None,
      checkpoint_when: None,
    },
    LatestFork::Initial,
  ) {
    Ok(token) => token,
    Err(_) => panic!("eukhe.rlm.child-answer has a valid version"),
  };

/// Persist the canonical full answer in the same commit as settlement.
pub(crate) async fn tx_put_answer(
  tx: &Tx,
  conversation_id: ConversationId,
  task_id: TaskId,
  text: String,
) -> SessionResult<()> {
  tx.doc_member(
    &CHILD_ANSWER_DOC,
    (conversation_id, &task_id.to_string()),
    &ChildAnswer { text },
  )
  .await?;
  Ok(())
}

/// Read only this child's current full result. Older records may still
/// carry that result on their row; a preview is never result data.
pub(crate) async fn read_answer(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  row: &ChildRow,
  cx: &Context,
) -> SessionResult<Option<String>> {
  let task_id = row.live_task().to_string();
  match reader
    .snapshot(&CHILD_ANSWER_DOC, (conversation_id, task_id.as_str()), cx)
    .await?
  {
    Some(value) => {
      let answer: ChildAnswer = from_json(&JsonValue::Object(value))?;
      Ok(Some(answer.text))
    }
    None => Ok(row.answer.clone()),
  }
}

/// The deterministic identity of the child of task `task_id` in parent
/// session `parent_session_id`: a rerun of the spawn names the same child.
pub(crate) fn child_identity(parent_session_id: &str, task_id: TaskId) -> RlmChildIdentity {
  let digest = Sha256::digest(format!("eukhe.rlm.child:{parent_session_id}:{task_id}"));
  let mut bytes = [0_u8; 16];
  bytes.copy_from_slice(&digest[..16]);
  let session_id = uuid::Builder::from_random_bytes(bytes).into_uuid();
  let simple = session_id.simple().to_string();
  RlmChildIdentity {
    rlm_child_id: format!("sub-{}", &simple[..8]),
    session_id: session_id.to_string(),
  }
}

/// The committed children of `conversation_id`.
pub(crate) async fn read_children(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<ChildrenState> {
  Ok(
    read_doc(reader, &CHILDREN_DOC, conversation_id, cx)
      .await?
      .unwrap_or_default(),
  )
}

/// The verdicts of the children of `conversation_id` that carry checks,
/// one line per child: `child <name>: <label> (<k>/<n> checks confirmed
/// on its final state)`, then the checks not confirmed, and a note when
/// the child has not ended. A child's verdict is what its harness read
/// from its acceptance, never the child's words. One document read; none
/// with no children.
///
/// # Errors
///
/// Document read failures.
pub(crate) async fn children_verdicts(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Vec<String>> {
  let state = read_children(harness, conversation_id, cx).await?;
  Ok(
    state
      .live()
      .filter_map(|row| {
        let verdict = row.acceptance.as_ref()?;
        let ended = if row.status.is_terminal() {
          ""
        } else {
          "; it has not ended yet"
        };
        Some(format!(
          "child {}: {}{ended}",
          row.session_name,
          verdict.summary()
        ))
      })
      .collect(),
  )
}

/// Whether any child of `conversation_id` is unsettled: its
/// `eukhe.rlm.child` task still owes the run or the admission of its
/// report. Autonomous continuations defer while this holds.
///
/// # Errors
///
/// Document read failures.
pub async fn has_unsettled_children(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<bool> {
  let state = read_children(reader, conversation_id, cx).await?;
  let mut unsettled = state.unsettled();
  Ok(unsettled.next().is_some())
}

/// The `eukhe.rlm.child` tasks of `conversation_id` that are unsettled,
/// in spawn order: the RLM quiescence barrier waits on each (a task's
/// report phase sets its row's `settled` once the owed report is
/// admitted; the barrier's parent-idle wait covers the report's turn).
///
/// # Errors
///
/// Document read failures.
pub async fn unsettled_child_tasks(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Vec<TaskId>> {
  let state = read_children(reader, conversation_id, cx).await?;
  Ok(
    state
      .unsettled()
      .map(|row| {
        row
          .reporter
          .map_or_else(|| row.live_task(), TaskId::from_number)
      })
      .collect(),
  )
}

/// The unsettled children of one conversation, as its own run outcome
/// counts them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnsettledChildren {
  /// How many children are unsettled.
  pub count: usize,
  /// The sum (wrapping) of their last progress tokens: it changes when
  /// any of them progresses or settles.
  pub progress: u64,
}

/// The unsettled children of `conversation_id`: how many, and their
/// progress (rule H5: a session waiting on a child progresses while the
/// child does).
///
/// # Errors
///
/// Document read failures.
pub async fn unsettled_children(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<UnsettledChildren> {
  let state = read_children(reader, conversation_id, cx).await?;
  Ok(
    state
      .unsettled()
      .fold(UnsettledChildren::default(), |sum, row| UnsettledChildren {
        count: sum.count + 1,
        progress: sum.progress.wrapping_add(row.progress.unwrap_or(0)),
      }),
  )
}

async fn tx_rows(tx: &Tx, conversation_id: ConversationId) -> SessionResult<Draft> {
  Ok(
    tx.doc(&CHILDREN_DOC, conversation_id)
      .await?
      .child("children")?,
  )
}

pub(super) fn missing_row(task_id: TaskId) -> SessionError {
  SessionError::error(format!("RLM child task {task_id} has no registry row"))
}

/// The row of the spawn `row_id` inside a commit. A re-task has its
/// own `task_id` for diagnostics, distinct from the spawn.
pub(crate) async fn tx_row(
  tx: &Tx,
  conversation_id: ConversationId,
  row_id: TaskId,
  task_id: TaskId,
) -> SessionResult<ChildRow> {
  let rows = tx_rows(tx, conversation_id).await?;
  let item = rows
    .get(row_id.to_string())?
    .ok_or_else(|| missing_row(task_id))?;
  Ok(from_json(&item.to_value()?)?)
}

/// Every row of the conversation inside a commit.
pub(crate) async fn tx_children(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<ChildrenState> {
  let value = tx.doc(&CHILDREN_DOC, conversation_id).await?.value()?;
  Ok(from_json(&value)?)
}

/// Write `row` inside a commit.
pub(crate) async fn tx_put_row(
  tx: &Tx,
  conversation_id: ConversationId,
  row: &ChildRow,
) -> SessionResult<()> {
  if let Some(answer) = &row.answer {
    tx_put_answer(tx, conversation_id, row.live_task(), answer.clone()).await?;
  }
  tx_rows(tx, conversation_id)
    .await?
    .set(row.task_id.to_string(), to_json(row)?)?;
  Ok(())
}

/// Remove the row of `task_id` inside a commit (a failed admission leaves no
/// child behind).
pub(crate) async fn tx_remove_row(
  tx: &Tx,
  conversation_id: ConversationId,
  task_id: TaskId,
) -> SessionResult<()> {
  tx_rows(tx, conversation_id)
    .await?
    .delete(task_id.to_string())?;
  Ok(())
}

/// Change the row of `task_id` inside a commit.
///
/// # Errors
///
/// `RLM child task {id} has no registry row` when the row is gone.
pub(crate) async fn tx_update_row(
  tx: &Tx,
  conversation_id: ConversationId,
  task_id: TaskId,
  change: impl FnOnce(&mut ChildRow),
) -> SessionResult<ChildRow> {
  let mut row = tx_row(tx, conversation_id, task_id, task_id).await?;
  change(&mut row);
  tx_put_row(tx, conversation_id, &row).await?;
  Ok(row)
}

/// Attribute the child's spend observed since the last attribution: the
/// delta between `cumulative` and the row's attributed total lands in the
/// parent's `pi.usage` (tools bucket, [`CHILD_USAGE_KEY`]) and one
/// `eukhe.child-usage-attributed` entry names the spawning assistant row
/// with the cumulative aggregate, in the same commit that advances the
/// row, so a rerun never bills twice. Without an assistant row to fold
/// (a spawn outside a model turn) the delta still bills, with no row.
pub(crate) async fn tx_attribute_usage(
  tx: &Tx,
  conversation_id: ConversationId,
  row: &mut ChildRow,
  cumulative: &Usage,
) -> SessionResult<()> {
  let attributed = row.usage.unwrap_or_default();
  let delta = usage_delta(cumulative, &attributed);
  if delta == Usage::default() {
    return Ok(());
  }
  record_usage(
    tx,
    conversation_id,
    UsageBucket::Tools,
    CHILD_USAGE_KEY,
    &delta,
  )
  .await?;
  let mut total = attributed;
  eukhe_durable::harness::usage::add_usage(&mut total, &delta);
  row.usage = Some(total);
  let cumulative_total = total;
  if let Some(target) = tx_attribution_target(tx, conversation_id).await? {
    // The row's aggregate is the row's own usage plus the CUMULATIVE
    // child usage; the entry is immutable, so `own` is always the
    // assistant row's own usage and never a prior aggregate.
    let aggregate = attributed_aggregate(&target.own, &cumulative_total, target.context_tokens);
    tx.append_entry(
      conversation_id,
      attribution_draft(target.entry_id, &delta, &aggregate)?,
    )
    .await?;
  }
  Ok(())
}

/// The parent assistant row a child-usage attribution targets.
struct AttributionTarget {
  entry_id: EntryId,
  /// The row's own model-facing context size (`totalTokens`).
  context_tokens: u64,
  /// The row's own usage — the immutable base every cumulative
  /// aggregate sums onto.
  own: Usage,
}

/// Resolve the attribution target of `conversation_id` inside a commit:
/// the newest assistant entry (TS `_findLastAssistantMessage`) and
/// its own usage; `None` when the conversation has no assistant row.
async fn tx_attribution_target(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<Option<AttributionTarget>> {
  let mut cursor = None;
  loop {
    let page = tx
      .scan_entries(
        EntryQuery::new(conversation_id),
        ATTRIBUTION_SCAN_PAGE,
        cursor,
      )
      .await?;
    let found = page
      .items
      .iter()
      .filter(|entry| entry.kind != CHILD_USAGE_ATTRIBUTED_KIND)
      .find_map(|entry| {
        entry_assistant_usage(entry).map(|usage| AttributionTarget {
          entry_id: entry.id,
          context_tokens: usage.total_tokens,
          own: usage,
        })
      });
    if let Some(target) = found {
      return Ok(Some(target));
    }
    if page.next.is_none() {
      return Ok(None);
    }
    cursor = page.next;
  }
}

/// Entries per attribution-target scan page.
const ATTRIBUTION_SCAN_PAGE: usize = 64;

/// What `current` adds over `previous`; a counter the host reports lower
/// (a restarted host recounting) adds nothing.
fn usage_delta(current: &Usage, previous: &Usage) -> Usage {
  let optional = |current: Option<u64>, previous: Option<u64>| {
    current.map(|value| value.saturating_sub(previous.unwrap_or(0)))
  };
  let cost = |current: f64, previous: f64| (current - previous).max(0.0);
  Usage {
    input: current.input.saturating_sub(previous.input),
    output: current.output.saturating_sub(previous.output),
    cache_read: current.cache_read.saturating_sub(previous.cache_read),
    cache_write: current.cache_write.saturating_sub(previous.cache_write),
    cache_write_1h: optional(current.cache_write_1h, previous.cache_write_1h)
      .filter(|value| *value > 0),
    reasoning: optional(current.reasoning, previous.reasoning).filter(|value| *value > 0),
    total_tokens: current.total_tokens.saturating_sub(previous.total_tokens),
    cost: UsageCost {
      input: cost(current.cost.input, previous.cost.input),
      output: cost(current.cost.output, previous.cost.output),
      cache_read: cost(current.cost.cache_read, previous.cost.cache_read),
      cache_write: cost(current.cost.cache_write, previous.cost.cache_write),
      total: cost(current.cost.total, previous.cost.total),
    },
  }
}

/// The selector errors of a roster lookup (TS `No direct RLM {kind}
/// matches ...` / `... is ambiguous ...`).
pub(crate) enum Resolved<'a> {
  One(&'a ChildRow),
  None,
  Ambiguous,
}

impl<'a> Resolved<'a> {
  pub(super) fn selected(self, target: &str, kind: &str) -> anyhow::Result<Option<&'a ChildRow>> {
    match self {
      Self::One(row) => Ok(Some(row)),
      Self::None => Ok(None),
      Self::Ambiguous => {
        anyhow::bail!("RLM {kind} selector \"{target}\" is ambiguous in the current parent session")
      }
    }
  }
}

/// The one row among `rows` that `target` selects.
pub(crate) fn resolve<'a>(rows: impl Iterator<Item = &'a ChildRow>, target: &str) -> Resolved<'a> {
  let mut found: Option<&ChildRow> = None;
  for row in rows.filter(|row| row.matches(target)) {
    if found.is_some() {
      return Resolved::Ambiguous;
    }
    found = Some(row);
  }
  found.map_or(Resolved::None, Resolved::One)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn child_identity_is_deterministic_per_task() {
    let first = child_identity("parent", TaskId::from_number(7));
    assert_eq!(first, child_identity("parent", TaskId::from_number(7)));
    assert_ne!(first, child_identity("parent", TaskId::from_number(8)));
    assert_ne!(first, child_identity("other", TaskId::from_number(7)));
    assert!(first.rlm_child_id.starts_with("sub-"));
    assert_eq!(first.rlm_child_id.len(), 12);
    assert!(first.session_id.starts_with(&first.rlm_child_id[4..]));
    assert!(uuid::Uuid::parse_str(&first.session_id).is_ok());
  }

  #[test]
  fn usage_delta_subtracts_the_attributed_total() {
    let previous = Usage {
      input: 10,
      output: 5,
      total_tokens: 15,
      cost: UsageCost {
        total: 0.5,
        ..UsageCost::default()
      },
      ..Usage::default()
    };
    let current = Usage {
      input: 25,
      output: 5,
      reasoning: Some(3),
      total_tokens: 33,
      cost: UsageCost {
        total: 1.25,
        ..UsageCost::default()
      },
      ..Usage::default()
    };
    assert_eq!(
      usage_delta(&current, &previous),
      Usage {
        input: 15,
        reasoning: Some(3),
        total_tokens: 18,
        cost: UsageCost {
          total: 0.75,
          ..UsageCost::default()
        },
        ..Usage::default()
      }
    );
    assert_eq!(usage_delta(&previous, &current), Usage::default());
  }
}
