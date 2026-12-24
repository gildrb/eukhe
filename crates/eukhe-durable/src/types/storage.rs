use std::ops::Deref;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::delta::Op;
use eukhe_chord::json::{JsonObject, JsonValue};
use futures::future::BoxFuture;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::documents::{
  DocumentAddress, DocumentBase, DocumentContent, DocumentCopySource, DocumentCreate,
  DocumentPoint, DocumentRecord, DocumentScope, StoredDocument,
};
use super::ids::{ConversationId, DocumentId, EntryId, Seq, SubmissionId, TaskId};
use super::json_serde::into_object;
use super::submissions::{SubmissionRecord, SubmissionStatus};
use super::tasks::{AnyTaskRecord, TaskStatus};
use super::transcript::{ConversationRecord, EntryRecord};
use crate::errors::StorageError;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page<T, C = Cursor> {
  pub items: Vec<T>,
  #[serde(default = "no_cursor", skip_serializing_if = "Option::is_none")]
  pub next: Option<C>,
}

fn no_cursor<C>() -> Option<C> {
  None
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cursor(Arc<JsonObject>);

impl Cursor {
  #[must_use]
  pub fn new(state: JsonObject) -> Self {
    Self(Arc::new(state))
  }

  #[must_use]
  pub fn state(&self) -> &Arc<JsonObject> {
    &self.0
  }
}

impl From<JsonObject> for Cursor {
  fn from(state: JsonObject) -> Self {
    Self::new(state)
  }
}

impl From<Arc<JsonObject>> for Cursor {
  fn from(state: Arc<JsonObject>) -> Self {
    Self(state)
  }
}

impl Deref for Cursor {
  type Target = JsonObject;

  fn deref(&self) -> &JsonObject {
    &self.0
  }
}

impl Serialize for Cursor {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_map(self.0.iter())
  }
}

impl<'de> Deserialize<'de> for Cursor {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    into_object(JsonValue::deserialize(deserializer)?).map(Self)
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanOrder {
  Ascending,
  Descending,
}

impl ScanOrder {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Ascending => "ascending",
      Self::Descending => "descending",
    }
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationQuery {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub owner_conversation_id: Option<ConversationId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub owner_task_id: Option<TaskId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub order: Option<ScanOrder>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryQuery {
  pub conversation_id: ConversationId,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub min_entry_id: Option<EntryId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub max_entry_id: Option<EntryId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub order: Option<ScanOrder>,
}

impl EntryQuery {
  #[must_use]
  pub fn new(conversation_id: ConversationId) -> Self {
    Self {
      conversation_id,
      min_entry_id: None,
      max_entry_id: None,
      order: None,
    }
  }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskQuery {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub conversation_id: Option<ConversationId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub kind: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub status: Option<TaskStatus>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub abort_requested: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub background: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub order: Option<ScanOrder>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionQuery {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub conversation_id: Option<ConversationId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub status: Option<SubmissionStatus>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub order: Option<ScanOrder>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentQuery {
  pub scope: DocumentScope,
  pub at: DocumentPoint,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredEntry {
  pub entry: EntryRecord,
  pub commit_seq: Seq,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum StorageWrite {
  #[serde(rename = "conversation")]
  Conversation { value: ConversationRecord },
  #[serde(rename = "entry")]
  Entry { value: EntryRecord },
  #[serde(rename = "task")]
  Task { value: AnyTaskRecord },
  #[serde(rename = "submission")]
  Submission { value: SubmissionRecord },
  #[serde(rename = "document.create")]
  DocumentCreate {
    record: DocumentCreate,
    content: DocumentBase,
  },
  #[serde(rename = "document.copy")]
  DocumentCopy {
    record: DocumentCreate,
    source: DocumentCopySource,
  },
  #[serde(rename = "document.change")]
  DocumentChange {
    id: DocumentId,
    content: DocumentContent,
  },
  #[serde(rename = "document.retire")]
  DocumentRetire { id: DocumentId },
}

#[derive(Debug, Clone, PartialEq)]
pub enum DocumentCommitChange {
  Document {
    record: DocumentRecord,
    conversation_id: Option<ConversationId>,
    version: Option<u64>,
    value: Option<Arc<JsonObject>>,
    ops: Arc<[Op]>,
  },
  Copy {
    record: DocumentRecord,
    conversation_id: ConversationId,
    source: DocumentCopySource,
  },
}

#[derive(Debug, Clone, PartialEq)]
pub enum CommitChange {
  Conversation(ConversationRecord),
  Entry(Arc<EntryRecord>),
  Task(AnyTaskRecord),
  Submission(SubmissionRecord),
  Document(DocumentCommitChange),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommitPublication {
  pub seq: Seq,
  pub changes: Vec<CommitChange>,
}

pub trait Storage: Send + Sync {
  fn commit<'a>(
    &'a self,
    writes: &'a [StorageWrite],
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Seq, StorageError>>;

  fn mint_id(&self) -> BoxFuture<'_, Result<u64, StorageError>>;

  fn conversation<'a>(
    &'a self,
    id: ConversationId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<ConversationRecord>, StorageError>>;

  fn scan_conversations<'a>(
    &'a self,
    query: &'a ConversationQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<ConversationRecord>, StorageError>>;

  fn entry<'a>(
    &'a self,
    id: EntryId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<StoredEntry>, StorageError>>;

  fn entry_in<'a>(
    &'a self,
    conversation_id: ConversationId,
    id: EntryId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<StoredEntry>, StorageError>>;

  fn find_latest_head_marker<'a>(
    &'a self,
    conversation_id: ConversationId,
    at_or_before_entry_id: Option<EntryId>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<EntryRecord>, StorageError>>;

  fn scan_entries<'a>(
    &'a self,
    query: &'a EntryQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<EntryRecord>, StorageError>>;

  fn task<'a>(
    &'a self,
    id: TaskId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<AnyTaskRecord>, StorageError>>;

  fn scan_tasks<'a>(
    &'a self,
    query: &'a TaskQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<AnyTaskRecord>, StorageError>>;

  fn submission<'a>(
    &'a self,
    id: SubmissionId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<SubmissionRecord>, StorageError>>;

  fn scan_submissions<'a>(
    &'a self,
    query: &'a SubmissionQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<SubmissionRecord>, StorageError>>;

  fn submission_by_request<'a>(
    &'a self,
    conversation_id: ConversationId,
    request_id: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<SubmissionRecord>, StorageError>>;

  fn find_document<'a>(
    &'a self,
    address: &'a DocumentAddress,
    at: DocumentPoint,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<DocumentRecord>, StorageError>>;

  fn document<'a>(
    &'a self,
    id: DocumentId,
    at: DocumentPoint,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<StoredDocument>, StorageError>>;

  fn scan_documents<'a>(
    &'a self,
    query: &'a DocumentQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<DocumentRecord>, StorageError>>;

  fn close<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, Result<(), StorageError>>;
}
