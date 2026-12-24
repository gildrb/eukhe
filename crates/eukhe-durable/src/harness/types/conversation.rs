use std::fmt;
use std::ops::Deref;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::json::JsonValue;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{Message, UserContent};
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

use super::agent::AgentChange;
use crate::session::{SessionError, SessionResult, Tx};
use crate::types::{
  AnyTaskRecord, ConversationId, ConversationOwnership, EntryDraft, EntryId, EntryRecord,
  SubmissionId, SubmissionRecord, TaskId,
};

pub type UserInput = UserContent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WhenBusy {
  Steer,
  FollowUp,
  Reject,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputEntry {
  pub kind: String,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    deserialize_with = "crate::types::json_serde::present"
  )]
  pub data: Option<JsonValue>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InputSubmissionDraft {
  pub request_id: Option<String>,
  pub content: UserInput,
  pub when_busy: Option<WhenBusy>,
  pub origin: InputOrigin,
  pub entry: Option<InputEntry>,
}

impl InputSubmissionDraft {
  #[must_use]
  pub fn new(content: impl Into<UserInput>) -> Self {
    Self {
      request_id: None,
      content: content.into(),
      when_busy: None,
      origin: InputOrigin::User,
      entry: None,
    }
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WriteSubmissionDraft {
  pub request_id: Option<String>,
  pub entry: EntryDraft,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SubmissionDraft {
  Input(InputSubmissionDraft),
  Write(WriteSubmissionDraft),
}

impl SubmissionDraft {
  #[must_use]
  pub fn request_id(&self) -> Option<&str> {
    match self {
      Self::Input(draft) => draft.request_id.as_deref(),
      Self::Write(draft) => draft.request_id.as_deref(),
    }
  }
}

impl From<InputSubmissionDraft> for SubmissionDraft {
  fn from(draft: InputSubmissionDraft) -> Self {
    Self::Input(draft)
  }
}

impl From<WriteSubmissionDraft> for SubmissionDraft {
  fn from(draft: WriteSubmissionDraft) -> Self {
    Self::Write(draft)
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettledSubmissionRecord(SubmissionRecord);

impl SettledSubmissionRecord {
  #[must_use]
  pub fn record(&self) -> &SubmissionRecord {
    &self.0
  }

  #[must_use]
  pub fn into_record(self) -> SubmissionRecord {
    self.0
  }
}

impl TryFrom<SubmissionRecord> for SettledSubmissionRecord {
  type Error = SubmissionRecord;

  fn try_from(record: SubmissionRecord) -> Result<Self, SubmissionRecord> {
    if record.state.is_settled() {
      Ok(Self(record))
    } else {
      Err(record)
    }
  }
}

impl Deref for SettledSubmissionRecord {
  type Target = SubmissionRecord;

  fn deref(&self) -> &SubmissionRecord {
    &self.0
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubmissionAbort {
  Aborted,
  AlreadyPlaced,
  Settled,
}

impl SubmissionAbort {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Aborted => "aborted",
      Self::AlreadyPlaced => "already_placed",
      Self::Settled => "settled",
    }
  }
}

pub trait Submission: Send + Sync {
  fn id(&self) -> SubmissionId;
  fn status(&self, cx: &Context) -> BoxFuture<'static, SessionResult<SubmissionRecord>>;
  fn wait(&self, cx: &Context) -> BoxFuture<'static, SessionResult<SettledSubmissionRecord>>;
  fn abort(&self, cx: &Context) -> BoxFuture<'static, SessionResult<SubmissionAbort>>;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConversationAbortOptions {
  pub background: bool,
}

pub trait ConversationHandle: Send + Sync {
  fn id(&self) -> ConversationId;
  fn submit(
    &self,
    submission: InputSubmissionDraft,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Arc<dyn Submission>>>;
  fn abort(
    &self,
    options: ConversationAbortOptions,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<()>>;
  fn wait_for_idle(&self, cx: &Context) -> BoxFuture<'static, SessionResult<()>>;
}

pub type ConversationInit =
  Box<dyn FnOnce(Tx, ConversationId) -> BoxFuture<'static, SessionResult<()>> + Send>;

pub struct ConversationCreateOptions {
  pub ownership: ConversationOwnership,
  pub agent: Option<AgentChange>,
  pub init: Option<ConversationInit>,
}

impl ConversationCreateOptions {
  #[must_use]
  pub fn new(ownership: ConversationOwnership) -> Self {
    Self {
      ownership,
      agent: None,
      init: None,
    }
  }
}

impl fmt::Debug for ConversationCreateOptions {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("ConversationCreateOptions")
      .field("ownership", &self.ownership)
      .field("agent", &self.agent)
      .field("init", &self.init.is_some())
      .finish()
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContextOptions {
  pub at: Option<EntryId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContextView {
  pub head: Option<Arc<EntryRecord>>,
  pub entries: Vec<Arc<EntryRecord>>,
  pub contributions: Vec<Arc<[Arc<Message>]>>,
  pub messages: Vec<Arc<Message>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionResult {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub entry_id: Option<EntryId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub submission_id: Option<SubmissionId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SchedulingState {
  Paused,
  Running,
  Closing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskBlockedReason {
  MissingTask,
  TaskTooOld,
  MigrationFailed,
}

impl TaskBlockedReason {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::MissingTask => "missing_task",
      Self::TaskTooOld => "task_too_old",
      Self::MigrationFailed => "migration_failed",
    }
  }
}

#[derive(Debug, Clone)]
pub enum TaskInspectionState {
  Running,
  Ready {
    migrates: bool,
  },
  Waiting {
    on: Vec<TaskId>,
  },
  Completing,
  Blocked {
    reason: TaskBlockedReason,
    error: Option<SessionError>,
  },
}

#[derive(Debug, Clone)]
pub struct TaskInspection {
  pub record: AnyTaskRecord,
  pub state: TaskInspectionState,
}

#[derive(Debug, Clone)]
pub struct HarnessInspection {
  pub scheduling: SchedulingState,
  pub tasks: Vec<TaskInspection>,
  pub submissions: Vec<SubmissionRecord>,
}
