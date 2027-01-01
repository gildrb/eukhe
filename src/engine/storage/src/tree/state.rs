use std::collections::HashMap;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{Applied, Journal, NodeId, RewindEffect, SessionTree, TreeOp, TreeRecord};
use crate::storage::jsonl::HistoryCommit;
use crate::types::{
  AnyTaskRecord, CommitChange, CommitPublication, ConversationRecord, DocumentCommitChange,
  DocumentCreate, DocumentId, DocumentRecordScope, EntryRecord, Seq, StorageWrite,
  SubmissionRecord,
};

pub use eukhe_types::daemon::StateTreeKind as StateKind;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum StateKey {
  Conversation(String),
  Entry(String),
  Task(String),
  Submission(String),
  Document(String),
}

impl StateKey {
  #[must_use]
  pub fn kind(&self) -> StateKind {
    match self {
      Self::Conversation(_) => StateKind::Conversation,
      Self::Entry(_) => StateKind::Entry,
      Self::Task(_) => StateKind::Task,
      Self::Submission(_) => StateKind::Submission,
      Self::Document(_) => StateKind::Document,
    }
  }

  #[must_use]
  pub fn id(&self) -> &str {
    {
      let (Self::Conversation(id)
      | Self::Entry(id)
      | Self::Task(id)
      | Self::Submission(id)
      | Self::Document(id)) = self;
      id
    }
  }
}

impl fmt::Display for StateKey {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(formatter, "{} {}", self.kind(), self.id())
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateNode {
  pub kind: StateKind,
  pub value: Arc<Value>,
}

impl Hash for StateNode {
  fn hash<H: Hasher>(&self, state: &mut H) {
    self.kind.hash(state);
    hash_json(&self.value, state);
  }
}

fn hash_json<H: Hasher>(value: &Value, state: &mut H) {
  match value {
    Value::Null => 0u8.hash(state),
    Value::Bool(b) => (1u8, b).hash(state),
    Value::Number(n) => (2u8, n).hash(state),
    Value::String(s) => (3u8, s).hash(state),
    Value::Array(items) => {
      (4u8, items.len()).hash(state);
      for item in items {
        hash_json(item, state);
      }
    }
    Value::Object(map) => {
      let entries = map.iter().fold(0u64, |sum, (key, item)| {
        let mut entry = DefaultHasher::new();
        key.hash(&mut entry);
        hash_json(item, &mut entry);
        sum.wrapping_add(entry.finish())
      });
      (5u8, map.len(), entries).hash(state);
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StateError {
  #[error("commit {seq}: {key} hangs under {parent}, which the state tree does not have")]
  UnknownParent {
    seq: Seq,
    key: StateKey,
    parent: StateKey,
  },
  #[error("commit {seq}: {key} is not in the state tree")]
  UnknownNode { seq: Seq, key: StateKey },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("cursor {cursor} is ahead of the state tree cursor {current}")]
pub struct CursorAhead {
  pub cursor: usize,
  pub current: usize,
}

enum Planned {
  Put {
    key: StateKey,
    parent: Option<StateKey>,
    node: StateNode,
  },
  Del {
    key: StateKey,
  },
}

enum TreeWrite {
  Record(Planned),
  Create(DocumentCreate),
  Change(DocumentId),
}

impl TreeWrite {
  fn project(write: &StorageWrite) -> Self {
    Self::Record(match write {
      StorageWrite::Conversation { value } => conversation_put(value),
      StorageWrite::Entry { value } => entry_put(value),
      StorageWrite::Task { value } => task_put(value),
      StorageWrite::Submission { value } => submission_put(value),
      StorageWrite::DocumentCreate { record, .. } | StorageWrite::DocumentCopy { record, .. } => {
        return Self::Create(record.clone());
      }
      StorageWrite::DocumentChange { id, .. } => return Self::Change(*id),
      StorageWrite::DocumentRetire { id } => Planned::Del {
        key: StateKey::Document(id.to_string()),
      },
    })
  }
}

#[derive(Default)]
pub struct TreeHistory {
  commits: Vec<(Seq, Vec<TreeWrite>)>,
  task_conversations: HashMap<String, String>,
}

impl TreeHistory {
  pub(crate) fn push(&mut self, seq: Seq, writes: &[StorageWrite]) {
    self.commits.push((
      seq,
      writes
        .iter()
        .map(|write| {
          if let StorageWrite::Task { value } = write {
            self
              .task_conversations
              .insert(value.id.to_string(), value.conversation_id.to_string());
          }
          TreeWrite::project(write)
        })
        .collect(),
    ));
  }

  #[must_use]
  pub fn commit_count(&self) -> usize {
    self.commits.len()
  }

  pub fn build(self, mut report: impl FnMut(Vec<Result<Applied, StateError>>)) -> StateTree {
    let mut tree = StateTree {
      task_conversations: self.task_conversations,
      ..StateTree::new()
    };
    for (seq, writes) in self.commits {
      report(tree.record_projected(seq, writes.into_iter()));
    }
    tree
  }
}

#[derive(Debug, Default)]
pub struct StateTree {
  journal: Journal<StateNode>,
  ids: HashMap<StateKey, NodeId>,
  keys: Vec<StateKey>,
  seq: Option<Seq>,
  task_conversations: HashMap<String, String>,
}

impl StateTree {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  pub fn record(&mut self, publication: &CommitPublication) -> Vec<Result<Applied, StateError>> {
    let seq = publication.seq;
    if self.seq.is_some_and(|last| seq <= last) {
      return Vec::new();
    }
    let mut planned = Vec::with_capacity(publication.changes.len());
    for change in &publication.changes {
      planned.push(match change {
        CommitChange::Conversation(record) => conversation_put(record),
        CommitChange::Entry(record) => entry_put(record),
        CommitChange::Task(record) => {
          self
            .task_conversations
            .insert(record.id.to_string(), record.conversation_id.to_string());
          task_put(record)
        }
        CommitChange::Submission(record) => submission_put(record),
        CommitChange::Document(DocumentCommitChange::Document {
          record,
          conversation_id,
          ..
        }) => {
          let key = StateKey::Document(record.id.to_string());
          if record.retired_at.is_some() {
            Planned::Del { key }
          } else {
            document_put(
              key,
              conversation_id.map(|id| StateKey::Conversation(id.to_string())),
              &record.kind,
              record.key.as_deref(),
              record.scope,
              record.created_at,
              seq,
            )
          }
        }
        CommitChange::Document(DocumentCommitChange::Copy {
          record,
          conversation_id,
          ..
        }) => document_put(
          StateKey::Document(record.id.to_string()),
          Some(StateKey::Conversation(conversation_id.to_string())),
          &record.kind,
          record.key.as_deref(),
          record.scope,
          record.created_at,
          seq,
        ),
      });
    }
    self.apply_commit(seq, planned)
  }

  #[must_use]
  pub fn from_history(history: &[HistoryCommit]) -> (Self, Vec<Result<Applied, StateError>>) {
    let mut tree = Self::new();
    for write in history.iter().flat_map(|commit| &commit.writes) {
      if let StorageWrite::Task { value } = write {
        tree
          .task_conversations
          .insert(value.id.to_string(), value.conversation_id.to_string());
      }
    }
    let results = history
      .iter()
      .flat_map(|commit| tree.record_writes(commit.seq, &commit.writes))
      .collect();
    (tree, results)
  }

  pub fn record_writes(
    &mut self,
    seq: Seq,
    writes: &[StorageWrite],
  ) -> Vec<Result<Applied, StateError>> {
    self.record_projected(seq, writes.iter().map(TreeWrite::project))
  }

  fn record_projected(
    &mut self,
    seq: Seq,
    writes: impl ExactSizeIterator<Item = TreeWrite>,
  ) -> Vec<Result<Applied, StateError>> {
    if self.seq.is_some_and(|last| seq <= last) {
      return Vec::new();
    }
    let mut planned = Vec::with_capacity(writes.len());
    let mut unknown = Vec::new();
    for write in writes {
      planned.push(match write {
        TreeWrite::Record(plan) => {
          if let Planned::Put {
            key: StateKey::Task(task),
            parent: Some(StateKey::Conversation(conversation)),
            ..
          } = &plan
          {
            self
              .task_conversations
              .insert(task.clone(), conversation.clone());
          }
          plan
        }
        TreeWrite::Create(record) => document_put(
          StateKey::Document(record.id.to_string()),
          match record.scope {
            DocumentRecordScope::Session => None,
            DocumentRecordScope::Conversation {
              conversation_id, ..
            } => Some(StateKey::Conversation(conversation_id.to_string())),
            DocumentRecordScope::Task { task_id } => {
              let task = task_id.to_string();
              Some(
                if let Some(conversation) = self.task_conversations.get(&task) {
                  StateKey::Conversation(conversation.clone())
                } else {
                  StateKey::Task(task)
                },
              )
            }
          },
          &record.kind,
          record.key.as_deref(),
          record.scope,
          seq,
          seq,
        ),
        TreeWrite::Change(id) => {
          let key = StateKey::Document(id.to_string());
          let earlier = planned.iter().rev().find_map(|plan| match plan {
            Planned::Put {
              key: planned_key,
              parent,
              node,
            } if *planned_key == key => Some((parent.clone(), node.clone())),
            Planned::Put { .. } | Planned::Del { .. } => None,
          });
          let current = earlier.or_else(|| {
            let node = self.journal.tree().get(*self.ids.get(&key)?)?;
            let parent = match node.parent {
              NodeId::ROOT => None,
              parent => Some(self.key(parent)?.clone()),
            };
            Some((parent, node.value.clone()))
          });
          let Some((parent, node)) = current else {
            unknown.push(StateError::UnknownNode { seq, key });
            continue;
          };
          let mut value = (*node.value).clone();
          value["changedAt"] = json!(seq);
          Planned::Put {
            key,
            parent,
            node: StateNode {
              kind: node.kind,
              value: Arc::new(value),
            },
          }
        }
      });
    }
    let mut results = self.apply_commit(seq, planned);
    results.extend(unknown.into_iter().map(Err));
    results
  }

  fn apply_commit(
    &mut self,
    seq: Seq,
    mut planned: Vec<Planned>,
  ) -> Vec<Result<Applied, StateError>> {
    let mut results = Vec::with_capacity(planned.len());
    let mut dels = Vec::new();
    loop {
      let before = results.len();
      let mut waiting = Vec::new();
      for plan in planned {
        let (key, parent, node) = match plan {
          Planned::Put { key, parent, node } => (key, parent, node),
          Planned::Del { key } => {
            dels.push(key);
            continue;
          }
        };
        let parent_id = if let Some(parent) = &parent {
          self
            .ids
            .get(parent)
            .copied()
            .filter(|id| self.journal.tree().contains(*id))
        } else {
          Some(NodeId::ROOT)
        };
        match parent_id {
          Some(parent_id) => {
            let keys = &mut self.keys;
            let id = *self.ids.entry(key).or_insert_with_key(|key| {
              keys.push(key.clone());
              NodeId(keys.len() as u64)
            });
            results.push(Ok(self.journal.push(TreeRecord::Do(TreeOp::Put {
              id,
              parent: parent_id,
              value: node,
            }))));
          }
          None => waiting.push(Planned::Put { key, parent, node }),
        }
      }
      planned = waiting;
      if planned.is_empty() || results.len() == before {
        break;
      }
    }
    for plan in planned {
      if let Planned::Put {
        key,
        parent: Some(parent),
        ..
      } = plan
      {
        results.push(Err(StateError::UnknownParent { seq, key, parent }));
      }
    }
    for key in dels {
      match self.ids.get(&key).copied() {
        Some(id) if self.journal.tree().contains(id) => {
          results.push(Ok(self.journal.push(TreeRecord::Do(TreeOp::Del { id }))));
        }
        Some(_) | None => results.push(Err(StateError::UnknownNode { seq, key })),
      }
    }
    self.seq = Some(seq);
    results
  }

  #[must_use]
  pub fn tree(&self) -> &SessionTree<StateNode> {
    self.journal.tree()
  }

  #[must_use]
  pub fn cursor(&self) -> usize {
    self.journal.records().len()
  }

  #[must_use]
  pub fn seq(&self) -> Option<Seq> {
    self.seq
  }

  #[must_use]
  pub fn key(&self, id: NodeId) -> Option<&StateKey> {
    let index = usize::try_from(id.0).ok()?.checked_sub(1)?;
    self.keys.get(index)
  }

  /// # Errors
  pub fn records_since(&self, cursor: usize) -> Result<&[TreeRecord<StateNode>], CursorAhead> {
    self
      .journal
      .records()
      .get(cursor..)
      .ok_or_else(|| self.ahead(cursor))
  }

  /// # Errors
  /// # Panics
  pub fn snapshot_at(&self, cursor: usize) -> Result<SessionTree<StateNode>, CursorAhead> {
    if cursor > self.cursor() {
      return Err(self.ahead(cursor));
    }
    Ok(self.journal.snapshot_at(cursor))
  }

  /// # Errors
  /// # Panics
  pub fn rewind_plan(&self, cursor: usize) -> Result<Vec<RewindEffect>, CursorAhead> {
    if cursor > self.cursor() {
      return Err(self.ahead(cursor));
    }
    Ok(self.journal.rewind_plan(cursor))
  }

  fn ahead(&self, cursor: usize) -> CursorAhead {
    CursorAhead {
      cursor,
      current: self.cursor(),
    }
  }
}

fn task_put(record: &AnyTaskRecord) -> Planned {
  Planned::Put {
    key: StateKey::Task(record.id.to_string()),
    parent: Some(StateKey::Conversation(record.conversation_id.to_string())),
    node: record_node(StateKind::Task, record),
  }
}

fn record_node(kind: StateKind, record: &impl Serialize) -> StateNode {
  StateNode {
    kind,
    value: Arc::new(serde_json::to_value(record).unwrap_or(Value::Null)),
  }
}

fn submission_put(record: &SubmissionRecord) -> Planned {
  Planned::Put {
    key: StateKey::Submission(record.id.to_string()),
    parent: Some(StateKey::Conversation(record.conversation_id.to_string())),
    node: record_node(StateKind::Submission, record),
  }
}

fn conversation_put(record: &ConversationRecord) -> Planned {
  Planned::Put {
    key: StateKey::Conversation(record.id.to_string()),
    parent: record
      .owner
      .map(|owner| owner.conversation_id)
      .or_else(|| record.parent.map(|parent| parent.conversation_id))
      .map(|id| StateKey::Conversation(id.to_string())),
    node: record_node(StateKind::Conversation, record),
  }
}

fn entry_put(record: &EntryRecord) -> Planned {
  Planned::Put {
    key: StateKey::Entry(record.id.to_string()),
    parent: Some(StateKey::Conversation(record.conversation_id.to_string())),
    node: StateNode {
      kind: StateKind::Entry,
      value: Arc::new(json!({
          "kind": record.kind,
          "conversationId": record.conversation_id,
          "head": record.head,
          "byTaskId": record.by_task_id,
      })),
    },
  }
}

fn document_put(
  key: StateKey,
  parent: Option<StateKey>,
  kind: &str,
  document_key: Option<&str>,
  scope: DocumentRecordScope,
  created_at: Seq,
  changed_at: Seq,
) -> Planned {
  Planned::Put {
    key,
    parent,
    node: StateNode {
      kind: StateKind::Document,
      value: Arc::new(json!({
          "kind": kind,
          "key": document_key,
          "scope": scope.scope().name(),
          "createdAt": created_at,
          "changedAt": changed_at,
      })),
    },
  }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
