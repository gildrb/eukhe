use super::host::{RlmChildHandback, RlmChildIdentity, RlmChildVerdict};
use super::work_list::Stopped;
use crate::orchestration::autonomous::read_doc;
use crate::orchestration::child_workspace::CheckRun;
use crate::session::observe::rlm_usage::{
  attributed_aggregate, attribution_draft, entry_assistant_usage, CHILD_USAGE_ATTRIBUTED_KIND,
};
use crate::storage::{v1_doc, Checkpoint};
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
  fn restored(mut self) -> Self {
    for row in self.children.values_mut() {
      row.apply_handback();
    }
    self
  }

  pub(super) fn live(&self) -> impl Iterator<Item = &ChildRow> + Clone {
    self.children.values().filter(|row| !row.is_deleted())
  }

  fn unsettled(&self) -> impl Iterator<Item = &ChildRow> {
    self.children.values().filter(|row| !row.settled())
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

/// Each status's terminal flag, `collect` name and roster name: the
/// three views of one status, in one table.
const STATUS_FACTS: &[(ChildStatus, bool, &str, &str)] = &[
  (ChildStatus::Spawning, false, "queued", "running"),
  (ChildStatus::Running, false, "running", "running"),
  (ChildStatus::Done, true, "done", "completed"),
  (ChildStatus::Stopped, true, "stopped", "stopped"),
  (ChildStatus::Error, true, "error", "error"),
  (ChildStatus::Cancelled, true, "cancelled", "cancelled"),
];

impl ChildStatus {
  fn facts(self) -> &'static (ChildStatus, bool, &'static str, &'static str) {
    STATUS_FACTS
      .iter()
      .find(|(status, ..)| *status == self)
      .expect("every child status has its row")
  }

  /// Whether the run reached its verdict (TS `run.status` past running).
  pub(crate) fn is_terminal(self) -> bool {
    self.facts().1
  }

  pub(crate) fn collect_status(self) -> &'static str {
    self.facts().2
  }

  pub(crate) fn roster_status(self) -> &'static str {
    self.facts().3
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
  tag = "status",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub(crate) enum ChildRun {
  Spawning {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance: Option<RlmChildVerdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
  },
  Running {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance: Option<RlmChildVerdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stopped: Option<Stopped>,
  },
  Done {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answer_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance: Option<RlmChildVerdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(default)]
    settled: bool,
    #[serde(default)]
    read: bool,
  },
  Stopped {
    stopped: Stopped,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answer_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance: Option<RlmChildVerdict>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(default)]
    settled: bool,
    #[serde(default)]
    read: bool,
  },
  Error {
    failure: ChildFailure,
    error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    answer_preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stopped: Option<Stopped>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance: Option<RlmChildVerdict>,
    #[serde(default)]
    settled: bool,
    #[serde(default)]
    read: bool,
  },
  Cancelled {
    error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    acceptance: Option<RlmChildVerdict>,
    #[serde(default)]
    settled: bool,
    #[serde(default)]
    read: bool,
  },
}

impl ChildRun {
  pub(crate) fn status(&self) -> ChildStatus {
    match self {
      Self::Spawning { .. } => ChildStatus::Spawning,
      Self::Running { .. } => ChildStatus::Running,
      Self::Done { .. } => ChildStatus::Done,
      Self::Stopped { .. } => ChildStatus::Stopped,
      Self::Error { .. } => ChildStatus::Error,
      Self::Cancelled { .. } => ChildStatus::Cancelled,
    }
  }

  pub(super) fn is_terminal(&self) -> bool {
    self.status().is_terminal()
  }

  pub(crate) fn collect_status(&self) -> &'static str {
    self.status().collect_status()
  }

  pub(crate) fn roster_status(&self) -> &'static str {
    self.status().roster_status()
  }

  pub(super) fn settled(&self) -> bool {
    match self {
      Self::Done { settled, .. }
      | Self::Stopped { settled, .. }
      | Self::Error { settled, .. }
      | Self::Cancelled { settled, .. } => *settled,
      Self::Spawning { .. } | Self::Running { .. } => false,
    }
  }

  pub(super) fn read(&self) -> bool {
    match self {
      Self::Done { read, .. }
      | Self::Stopped { read, .. }
      | Self::Error { read, .. }
      | Self::Cancelled { read, .. } => *read,
      Self::Spawning { .. } | Self::Running { .. } => false,
    }
  }

  pub(crate) fn answer_preview(&self) -> Option<&str> {
    match self {
      Self::Done { answer_preview, .. }
      | Self::Stopped { answer_preview, .. }
      | Self::Error { answer_preview, .. } => answer_preview.as_deref(),
      Self::Spawning { .. } | Self::Running { .. } | Self::Cancelled { .. } => None,
    }
  }

  pub(crate) fn error(&self) -> Option<&str> {
    match self {
      Self::Spawning { error, .. } | Self::Done { error, .. } | Self::Stopped { error, .. } => {
        error.as_deref()
      }
      Self::Error { error, .. } | Self::Cancelled { error, .. } => Some(error.as_str()),
      Self::Running { .. } => None,
    }
  }

  pub(crate) fn failure(&self) -> Option<ChildFailure> {
    match self {
      Self::Error { failure, .. } => Some(*failure),
      Self::Spawning { .. }
      | Self::Running { .. }
      | Self::Done { .. }
      | Self::Stopped { .. }
      | Self::Cancelled { .. } => None,
    }
  }

  pub(crate) fn stopped(&self) -> Option<&Stopped> {
    match self {
      Self::Stopped { stopped, .. } => Some(stopped),
      Self::Running { stopped, .. } | Self::Error { stopped, .. } => stopped.as_ref(),
      Self::Spawning { .. } | Self::Done { .. } | Self::Cancelled { .. } => None,
    }
  }

  pub(crate) fn acceptance(&self) -> Option<&RlmChildVerdict> {
    match self {
      Self::Spawning { acceptance, .. }
      | Self::Running { acceptance, .. }
      | Self::Done { acceptance, .. }
      | Self::Stopped { acceptance, .. }
      | Self::Error { acceptance, .. }
      | Self::Cancelled { acceptance, .. } => acceptance.as_ref(),
    }
  }

  fn begin_task() -> Self {
    Self::Running {
      acceptance: None,
      stopped: None,
    }
  }

  fn start(self) -> Self {
    match self {
      Self::Spawning { acceptance, .. } => Self::Running {
        acceptance,
        stopped: None,
      },
      other => other,
    }
  }

  fn failed(
    self,
    failure: ChildFailure,
    error: String,
    acceptance: Option<RlmChildVerdict>,
    settled: bool,
  ) -> Self {
    let acceptance = acceptance.or_else(|| self.acceptance().cloned());
    Self::Error {
      failure,
      error,
      answer_preview: None,
      stopped: None,
      acceptance,
      settled,
      read: false,
    }
  }

  fn answered(
    self,
    answer_preview: Option<String>,
    acceptance: Option<RlmChildVerdict>,
    stopped: Option<Stopped>,
  ) -> Self {
    let acceptance = acceptance.or_else(|| self.acceptance().cloned());
    match stopped {
      Some(stopped) => Self::Stopped {
        stopped,
        answer_preview,
        acceptance,
        error: None,
        settled: false,
        read: false,
      },
      None => Self::Done {
        answer_preview,
        acceptance,
        error: None,
        settled: false,
        read: false,
      },
    }
  }

  fn note_stopped(self, stopped: Option<Stopped>) -> Self {
    match self {
      Self::Running { acceptance, .. } => Self::Running {
        acceptance,
        stopped,
      },
      other => other,
    }
  }

  fn integrated(self) -> Self {
    match self {
      Self::Running {
        acceptance,
        stopped,
      } => match stopped {
        Some(stopped) => Self::Stopped {
          stopped,
          answer_preview: None,
          acceptance,
          error: None,
          settled: false,
          read: false,
        },
        None => Self::Done {
          answer_preview: None,
          acceptance,
          error: None,
          settled: false,
          read: false,
        },
      },
      Self::Spawning { acceptance, .. } => Self::Done {
        answer_preview: None,
        acceptance,
        error: None,
        settled: false,
        read: false,
      },
      other => other,
    }
  }

  fn settle(self) -> Self {
    self.with_settled(true)
  }

  fn with_settled(self, settled: bool) -> Self {
    match self {
      Self::Done {
        answer_preview,
        acceptance,
        error,
        read,
        settled: _,
      } => Self::Done {
        answer_preview,
        acceptance,
        error,
        settled,
        read,
      },
      Self::Stopped {
        stopped,
        answer_preview,
        acceptance,
        error,
        read,
        settled: _,
      } => Self::Stopped {
        stopped,
        answer_preview,
        acceptance,
        error,
        settled,
        read,
      },
      Self::Error {
        failure,
        error,
        answer_preview,
        stopped,
        acceptance,
        read,
        settled: _,
      } => Self::Error {
        failure,
        error,
        answer_preview,
        stopped,
        acceptance,
        settled,
        read,
      },
      Self::Cancelled {
        error,
        acceptance,
        read,
        settled: _,
      } => Self::Cancelled {
        error,
        acceptance,
        settled,
        read,
      },
      other @ (Self::Spawning { .. } | Self::Running { .. }) => other,
    }
  }

  fn mark_read(self) -> Self {
    match self {
      Self::Done {
        answer_preview,
        acceptance,
        error,
        settled,
        read: _,
      } => Self::Done {
        answer_preview,
        acceptance,
        error,
        settled,
        read: true,
      },
      Self::Stopped {
        stopped,
        answer_preview,
        acceptance,
        error,
        settled,
        read: _,
      } => Self::Stopped {
        stopped,
        answer_preview,
        acceptance,
        error,
        settled,
        read: true,
      },
      Self::Error {
        failure,
        error,
        answer_preview,
        stopped,
        acceptance,
        settled,
        read: _,
      } => Self::Error {
        failure,
        error,
        answer_preview,
        stopped,
        acceptance,
        settled,
        read: true,
      },
      Self::Cancelled {
        error,
        acceptance,
        settled,
        read: _,
      } => Self::Cancelled {
        error,
        acceptance,
        settled,
        read: true,
      },
      other @ (Self::Spawning { .. } | Self::Running { .. }) => other,
    }
  }

  fn cancelled(self, error: String) -> Self {
    match self {
      Self::Spawning { acceptance, .. } | Self::Running { acceptance, .. } => Self::Cancelled {
        error,
        acceptance,
        settled: false,
        read: false,
      },
      other => other,
    }
  }

  fn mark_deleted(self, reason: &str) -> Self {
    let record = |error: Option<String>| Some(error.unwrap_or_else(|| reason.to_owned()));
    match self {
      Self::Spawning { error, acceptance } => Self::Spawning {
        acceptance,
        error: record(error),
      },
      Self::Done {
        answer_preview,
        acceptance,
        error,
        settled,
        read,
      } => Self::Done {
        answer_preview,
        acceptance,
        error: record(error),
        settled,
        read,
      },
      Self::Stopped {
        stopped,
        answer_preview,
        acceptance,
        error,
        settled,
        read,
      } => Self::Stopped {
        stopped,
        answer_preview,
        acceptance,
        error: record(error),
        settled,
        read,
      },
      other => other,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(
  clippy::struct_excessive_bools,
  reason = "the persisted row's independent flags (replied, worker), each its own field on the wire"
)]
pub(crate) struct ChildRow {
  pub(crate) task_id: u64,
  pub(crate) rlm_child_id: String,
  pub(crate) session_id: String,
  pub(crate) session_name: String,
  pub(crate) label: String,
  pub(crate) started_at: f64,
  #[serde(flatten)]
  pub(crate) run: ChildRun,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) active_session_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) session_dir: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) model: Option<String>,
  #[serde(default)]
  pub(crate) replied_since_task: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) deletion: Option<ChildDeletion>,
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
  pub(crate) patch: Option<eukhe_bend::rules::agent_tree::Patch>,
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
    if let Self::Done { handback } = self {
      Some(handback)
    } else {
      None
    }
  }

  pub(crate) fn text(&self) -> String {
    match self {
      Self::Done { handback } => handback.text(),
      Self::Failed { error } => {
        format!("Workspace hand-back failed: {error}. The child's checkout was not cleaned up.")
      }
    }
  }

  pub(crate) fn cut_checks(&self) -> Option<RlmChildHandback> {
    let handback = self.integrated()?;
    let pending = |check: &CheckRun| matches!(check, CheckRun::Pending);
    let cut = |check: &CheckRun| {
      if let CheckRun::Pending = check {
        CheckRun::NotRun {
          error: CHECKS_CUT.to_owned(),
        }
      } else {
        check.clone()
      }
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
  fn transition(&mut self, apply: impl FnOnce(ChildRun) -> ChildRun) {
    let run = std::mem::replace(
      &mut self.run,
      ChildRun::Running {
        acceptance: None,
        stopped: None,
      },
    );
    self.run = apply(run);
  }

  pub(crate) fn status(&self) -> ChildStatus {
    self.run.status()
  }

  pub(crate) fn settled(&self) -> bool {
    self.run.settled()
  }

  pub(crate) fn read(&self) -> bool {
    self.run.read()
  }

  pub(super) fn idle(&self) -> bool {
    self.run.settled() && self.run.is_terminal()
  }

  pub(super) fn available(&self) -> bool {
    self.idle() && self.report_submission.is_none() && self.deletion.is_none()
  }

  pub(super) fn unread_result(&self) -> bool {
    self.run.is_terminal() && !self.run.read()
  }

  pub(super) fn mark_deleted(&mut self, reason: &str) {
    self.deletion = Some(ChildDeletion::Deleted);
    self.transition(|run| run.mark_deleted(reason));
  }

  pub(super) fn settle(&mut self) {
    self.transition(ChildRun::settle);
  }

  pub(super) fn with_settled(&mut self, settled: bool) {
    self.transition(|run| run.with_settled(settled));
  }

  pub(super) fn mark_read(&mut self) {
    self.transition(ChildRun::mark_read);
  }

  pub(super) fn cancelled(&mut self, error: String) {
    self.transition(|run| run.cancelled(error));
  }

  pub(super) fn started(&mut self) {
    self.transition(ChildRun::start);
  }

  pub(super) fn begin_task(&mut self) {
    self.transition(|_run| ChildRun::begin_task());
  }

  pub(super) fn failed(
    &mut self,
    failure: ChildFailure,
    error: String,
    acceptance: Option<RlmChildVerdict>,
    settled: bool,
  ) {
    self.transition(|run| run.failed(failure, error, acceptance, settled));
  }

  pub(super) fn answered(
    &mut self,
    answer_preview: Option<String>,
    acceptance: Option<RlmChildVerdict>,
    stopped: Option<Stopped>,
  ) {
    self.transition(|run| run.answered(answer_preview, acceptance, stopped));
    self.apply_handback();
  }

  fn apply_handback(&mut self) {
    let Some(HandbackOutcome::Failed { error }) = &self.handback else {
      return;
    };
    if matches!(self.run, ChildRun::Done { .. } | ChildRun::Stopped { .. }) {
      self.reject_answer(ChildFailure::Handback, error.clone());
    }
  }

  pub(super) fn reject_answer(&mut self, failure: ChildFailure, error: String) {
    self.transition(|run| {
      let failed = |answer_preview, stopped, acceptance, settled, read| ChildRun::Error {
        failure,
        error,
        answer_preview,
        stopped,
        acceptance,
        settled,
        read,
      };
      match run {
        ChildRun::Done {
          answer_preview,
          acceptance,
          settled,
          read,
          ..
        } => failed(answer_preview, None, acceptance, settled, read),
        ChildRun::Stopped {
          answer_preview,
          stopped,
          acceptance,
          settled,
          read,
          ..
        } => failed(answer_preview, Some(stopped), acceptance, settled, read),
        other => other,
      }
    });
  }

  pub(super) fn note_stopped(&mut self, stopped: Option<Stopped>) {
    self.transition(|run| run.note_stopped(stopped));
  }

  pub(super) fn integrated(&mut self) {
    self.transition(ChildRun::integrated);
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

static CHILD_ANSWER_DOC: ConversationDocFamily<ChildAnswer, ChildAnswer> = if let Ok(token) =
  ConversationDocFamily::define(
    DocFamilyDefinition {
      kind: "eukhe.rlm.child-answer",
      version: 1,
      initial: |seed| seed,
      migrate: None,
      checkpoint_when: None,
    },
    LatestFork::Initial,
  ) {
  token
} else {
  panic!("eukhe.rlm.child-answer has a valid version")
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
  reader
    .snapshot(&CHILD_ANSWER_DOC, (conversation_id, task_id.as_str()), cx)
    .await?
    .map_or_else(
      || Ok(row.answer.clone()),
      |value| {
        let answer: ChildAnswer = from_json(&JsonValue::Object(value))?;
        Ok(Some(answer.text))
      },
    )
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
      .unwrap_or_default()
      .restored(),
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
        let verdict = row.run.acceptance()?;
        let ended = if row.run.is_terminal() {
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ChildActivity {
  pub(crate) running: usize,
  pub(crate) queued: usize,
  pub(crate) pending_reports: usize,
  pub(crate) finished: usize,
  pub(crate) unsettled: usize,
}

pub(crate) async fn child_activity(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<ChildActivity> {
  let state = read_children(reader, conversation_id, cx).await?;
  Ok(activity_of(&state))
}

pub(super) fn activity_of(state: &ChildrenState) -> ChildActivity {
  let mut activity = ChildActivity::default();
  for row in state.children.values() {
    activity.unsettled += usize::from(!row.settled());
    if row.is_deleted() {
      continue;
    }
    match row.status() {
      ChildStatus::Spawning => activity.queued += 1,
      ChildStatus::Running => activity.running += 1,
      ChildStatus::Done | ChildStatus::Stopped | ChildStatus::Error | ChildStatus::Cancelled => {
        if !row.read() && (!row.settled() || row.report_submission.is_some()) {
          activity.pending_reports += 1;
        } else {
          activity.finished += 1;
        }
      }
    }
  }
  activity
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
  let Some(item) = rows.get(row_id.to_string())? else {
    return Err(::core::convert::Into::into(missing_row(task_id)));
  };
  let mut row: ChildRow = from_json(&item.to_value()?)?;
  row.apply_handback();
  Ok(row)
}

pub(crate) async fn tx_children(
  tx: &Tx,
  conversation_id: ConversationId,
) -> SessionResult<ChildrenState> {
  let value = tx.doc(&CHILDREN_DOC, conversation_id).await?.value()?;
  Ok(from_json::<ChildrenState>(&value)?.restored())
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
    if let Self::One(row) = self {
      Ok(Some(row))
    } else if let Self::None = self {
      Ok(None)
    } else {
      anyhow::bail!("RLM {kind} selector \"{target}\" is ambiguous in the current parent session")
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
#[path = "registry_tests.rs"]
mod tests;
