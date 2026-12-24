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

pub(crate) const CHILD_USAGE_KEY: &str = "eukhe.rlm.child";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct ChildrenState {
  pub(crate) children: IndexMap<String, ChildRow>,
}

impl ChildrenState {
  pub(super) fn live(&self) -> impl Iterator<Item = &ChildRow> + Clone {
    self.children.values().filter(|row| !row.is_deleted())
  }

  fn unsettled(&self) -> impl Iterator<Item = &ChildRow> {
    self.children.values().filter(|row| !row.settled)
  }

  pub(super) fn select(&self, target: &str, kind: &str) -> anyhow::Result<Option<&ChildRow>> {
    resolve(self.live(), target).selected(target, kind)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ChildStatus {
  Spawning,
  Running,
  Done,
  Stopped,
  Error,
  Cancelled,
}

impl ChildStatus {
  pub(crate) fn is_terminal(self) -> bool {
    match self {
      Self::Spawning | Self::Running => false,
      Self::Done | Self::Stopped | Self::Error | Self::Cancelled => true,
    }
  }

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

  pub(crate) fn roster_status(self) -> &'static str {
    match self {
      Self::Spawning => "running",
      Self::Done => "completed",
      Self::Running | Self::Stopped | Self::Error | Self::Cancelled => self.collect_status(),
    }
  }
}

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
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) error: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) failure: Option<ChildFailure>,
  #[serde(default)]
  pub(crate) replied_since_task: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) deletion: Option<ChildDeletion>,
  #[serde(default)]
  pub(crate) settled: bool,
  #[serde(default)]
  pub(crate) read: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) report_submission: Option<SubmissionId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) usage: Option<Usage>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) progress: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) reporter: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) handback: Option<HandbackOutcome>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) phase: Option<String>,
  #[serde(default, skip_serializing)]
  pub(crate) answer: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) task: Option<u64>,
  #[serde(default, skip_serializing_if = "std::ops::Not::not")]
  pub(crate) worker: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) acceptance: Option<RlmChildVerdict>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) patch: Option<eukhe_bend::rules::agent_tree::Patch>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) stopped: Option<Stopped>,
}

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

  pub(crate) fn text(&self) -> String {
    match self {
      Self::Done { handback } => handback.text(),
      Self::Failed { error } => format!(
        "Workspace hand-back failed: {error}. The child's copy stays in place; nothing was lost."
      ),
    }
  }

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

const CHECKS_CUT: &str = "an abort stopped the checks after the integration";

impl ChildRow {
  pub(super) fn idle(&self) -> bool {
    self.settled && self.status.is_terminal()
  }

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

  pub(crate) fn matches(&self, target: &str) -> bool {
    self.matches_id(target) || self.session_name == target
  }

  pub(crate) fn matches_id(&self, target: &str) -> bool {
    self.rlm_child_id == target
      || self.active_session_id.as_deref() == Some(target)
      || self.session_id == target
  }

  pub(crate) fn task_id(&self) -> TaskId {
    TaskId::from_number(self.task_id)
  }

  pub(crate) fn live_task(&self) -> TaskId {
    TaskId::from_number(self.task.unwrap_or(self.task_id))
  }

  pub(crate) fn delete_requested(&self) -> bool {
    self.deletion.is_some()
  }

  pub(crate) fn is_deleted(&self) -> bool {
    self.deletion == Some(ChildDeletion::Deleted)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ChildDeletion {
  Requested,
  Deleted,
}

pub(crate) static CHILDREN_DOC: ConversationDoc<ChildrenState> = v1_doc(
  "eukhe.rlm.children",
  LatestFork::Initial,
  Checkpoint::Default,
);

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

/// # Errors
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

/// # Errors
pub async fn has_unsettled_children(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<bool> {
  let state = read_children(reader, conversation_id, cx).await?;
  let mut unsettled = state.unsettled();
  Ok(unsettled.next().is_some())
}

/// # Errors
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnsettledChildren {
  pub count: usize,
  pub progress: u64,
}

/// # Errors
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

pub(crate) async fn tx_children(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<ChildrenState> {
  let value = tx.doc(&CHILDREN_DOC, conversation_id).await?.value()?;
  Ok(from_json(&value)?)
}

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

/// # Errors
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
    let aggregate = attributed_aggregate(&target.own, &cumulative_total, target.context_tokens);
    tx.append_entry(
      conversation_id,
      attribution_draft(target.entry_id, &delta, &aggregate)?,
    )
    .await?;
  }
  Ok(())
}

struct AttributionTarget {
  entry_id: EntryId,
  context_tokens: u64,
  own: Usage,
}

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

const ATTRIBUTION_SCAN_PAGE: usize = 64;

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
