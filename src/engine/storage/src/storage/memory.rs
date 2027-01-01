use std::collections::{BTreeSet, HashMap};
use std::ops::Bound;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eukhe_chord::context::Context;
use eukhe_chord::delta::{try_apply_immutable_batches, BatchError, Op};
use eukhe_chord::json::{JsonValue, MAX_SAFE_INTEGER};
use futures::future::BoxFuture;
use indexmap::IndexMap;

use super::common::{
  cursor_id, failure, failure_with_cause, is_alive_at, is_current_only, page, PageItem,
};
use super::scan::{scan_start, ScanStart};
use super::{checked_copy_source, record_address};
use crate::errors::StorageError;
use crate::types::{
  AnyTaskRecord, ConversationId, ConversationQuery, ConversationRecord, Cursor, DocumentAddress,
  DocumentBase, DocumentContent, DocumentCreate, DocumentId, DocumentPoint, DocumentQuery,
  DocumentRecord, DocumentScope, EntryId, EntryQuery, EntryRecord, Page, ScanOrder, Seq, Storage,
  StorageWrite, StoredDocument, StoredEntry, SubmissionId, SubmissionQuery, SubmissionRecord,
  SubmissionStatus, TaskId, TaskQuery, TaskStatus,
};
use eukhe_types::daemon::StateTreeKind as TableName;

#[derive(Clone, Debug)]
struct DocumentRevision {
  content: DocumentContent,
  seq: Seq,
}

#[derive(Clone, Debug)]
struct StoredDocumentState {
  record: DocumentRecord,
  revisions: Vec<DocumentRevision>,
}

#[derive(Debug, Default)]
struct DocumentAction {
  create: Option<DocumentCreate>,
  content: Option<DocumentContent>,
  retire: bool,
}

impl DocumentAction {
  fn makes_current(&self) -> bool {
    self.create.is_some() && !self.retire
  }
}

type DocumentActions = IndexMap<DocumentId, DocumentAction>;

#[derive(Clone, Debug, Default)]
struct DocumentAddressIndex {
  ids: BTreeSet<u64>,
  current_id: Option<u64>,
}

const TASK_STATUSES: usize = TaskStatus::Terminal as usize + 1;
const SUBMISSION_STATUSES: usize = SubmissionStatus::Unanswered as usize + 1;

fn index_status(
  ids: &mut BTreeSet<u64>,
  by_status: &mut [BTreeSet<u64>],
  id: u64,
  previous: Option<usize>,
  status: usize,
) {
  if previous == Some(status) {
    return;
  }
  if let Some(previous) = previous {
    by_status[previous].remove(&id);
  } else {
    ids.insert(id);
  }
  by_status[status].insert(id);
}

#[derive(Debug, Default)]
struct State {
  record_types: HashMap<u64, TableName>,
  conversations: HashMap<u64, ConversationRecord>,
  conversation_ids: BTreeSet<u64>,
  conversation_ids_by_owner_conversation: HashMap<u64, BTreeSet<u64>>,
  conversation_ids_by_owner_task: HashMap<u64, BTreeSet<u64>>,
  entries: HashMap<u64, EntryRecord>,
  entry_ids: HashMap<u64, BTreeSet<u64>>,
  head_entry_ids: HashMap<u64, BTreeSet<u64>>,
  entry_commit_seqs: HashMap<u64, Seq>,
  tasks: HashMap<u64, AnyTaskRecord>,
  task_ids: BTreeSet<u64>,
  task_ids_by_status: [BTreeSet<u64>; TASK_STATUSES],
  submissions: HashMap<u64, SubmissionRecord>,
  submission_ids: BTreeSet<u64>,
  submission_ids_by_status: [BTreeSet<u64>; SUBMISSION_STATUSES],
  submission_ids_by_request: HashMap<u64, HashMap<String, u64>>,
  documents: HashMap<u64, StoredDocumentState>,
  document_addresses: HashMap<DocumentAddress, DocumentAddressIndex>,
  document_ids_by_scope: HashMap<DocumentScope, BTreeSet<u64>>,
  next_id: u64,
  next_seq: u64,
  closed: bool,
}

fn ids_after(ids: &BTreeSet<u64>, after: Option<i64>) -> impl Iterator<Item = u64> + '_ {
  let start = after
    .and_then(|id| u64::try_from(id).ok())
    .map_or(Bound::Unbounded, Bound::Excluded);
  ids.range((start, Bound::Unbounded)).copied()
}

fn scan_page<'a, T: PageItem + Clone + 'a>(
  ids: &BTreeSet<u64>,
  start: ScanStart,
  limit: usize,
  lookup: impl Fn(u64) -> Option<&'a T>,
) -> Page<T> {
  match start.order {
    ScanOrder::Ascending => page(
      ids_after(ids, start.after).filter_map(lookup),
      limit,
      start.order,
    ),
    ScanOrder::Descending => {
      let end = start.after.map_or(Bound::Unbounded, |id| {
        Bound::Excluded(u64::try_from(id).unwrap_or(0))
      });
      let ids = ids.range((Bound::Unbounded, end)).rev().copied();
      page(ids.filter_map(lookup), limit, start.order)
    }
  }
}

fn ids_at_or_below(ids: &BTreeSet<u64>, upper: f64) -> impl Iterator<Item = u64> + '_ {
  let end = if upper < 0.0 {
    None
  } else if upper >= MAX_SAFE_INTEGER {
    Some(Bound::Unbounded)
  } else {
    #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "a non-negative safe integer"
    )]
    Some(Bound::Included(upper.floor() as u64))
  };
  end
    .into_iter()
    .flat_map(move |end| ids.range((Bound::Unbounded, end)).rev().copied())
}

#[expect(
  clippy::cast_precision_loss,
  reason = "IDs are safe integers, exact as JS numbers"
)]
fn id_number(id: u64) -> f64 {
  id as f64
}

fn materialize(
  state: &State,
  id: DocumentId,
  at: DocumentPoint,
) -> Result<Option<StoredDocument>, StorageError> {
  let Some(stored) = state.documents.get(&id.get()) else {
    return Ok(None);
  };
  let revisions = match at {
    DocumentPoint::Current => &stored.revisions[..],
    DocumentPoint::At(at) => {
      if is_current_only(stored.record.scope) {
        return Err(StorageError::request(format!(
          "Document {id} does not retain historical content"
        )));
      }
      &stored.revisions[..stored
        .revisions
        .partition_point(|revision| revision.seq <= at)]
    }
  };
  if !is_alive_at(&stored.record, at) {
    return Ok(None);
  }
  let Some((base_index, base)) =
    revisions
      .iter()
      .enumerate()
      .rev()
      .find_map(|(index, revision)| match &revision.content {
        DocumentContent::Base(base) => Some((index, base)),
        DocumentContent::Delta(_) => None,
      })
  else {
    return Err(failure(format!("Document {id} is missing a required base")));
  };
  let tail = &revisions[base_index + 1..];
  let batches = tail.iter().map(|revision| match &revision.content {
    DocumentContent::Delta(delta) if delta.version == base.version => Ok(&delta.ops[..]),
    DocumentContent::Base(_) | DocumentContent::Delta(_) => Err(failure(format!(
      "Document {id} crosses a stored version boundary without a base"
    ))),
  });
  let value = try_apply_immutable_batches::<_, &[Op], StorageError>(
    &JsonValue::Object(base.value.clone()),
    batches,
  )
  .map_err(|error| match error {
    BatchError::Delta(error) => StorageError::failed(error),
    BatchError::Source(error) => error,
  })?;
  let JsonValue::Object(value) = value else {
    return Err(failure(format!(
      "Document {id} materialized to a non-object value"
    )));
  };
  Ok(Some(StoredDocument {
    record: stored.record.clone(),
    version: base.version,
    value,
    deltas_since_base: tail.len() as u64,
  }))
}

fn segments(
  state: &State,
  conversation_id: ConversationId,
  min_entry_id: f64,
  max_entry_id: f64,
) -> Result<impl Iterator<Item = (u64, f64)> + '_, StorageError> {
  if !state.conversations.contains_key(&conversation_id.get()) {
    return Err(StorageError::request(format!(
      "Unknown conversation: {conversation_id}"
    )));
  }
  let first = (conversation_id.get(), max_entry_id);
  let (mut current, mut upper) = first;
  let ancestors = std::iter::from_fn(move || {
    let parent = state.conversations[&current].parent?;
    upper = upper.min(id_number(parent.at.get()));
    current = parent.conversation_id.get();
    (upper >= min_entry_id).then_some((current, upper))
  });
  Ok(std::iter::once(first).chain(ancestors))
}

fn descending_entries<'a>(
  state: &'a State,
  index: &'a HashMap<u64, BTreeSet<u64>>,
  conversation_id: ConversationId,
  min: f64,
  max: f64,
) -> Result<impl Iterator<Item = &'a EntryRecord>, StorageError> {
  Ok(
    segments(state, conversation_id, min, max)?.flat_map(move |(segment, upper)| {
      index
        .get(&segment)
        .into_iter()
        .flat_map(move |ids| ids_at_or_below(ids, upper))
        .take_while(move |&id| id_number(id) >= min)
        .map(|id| &state.entries[&id])
    }),
  )
}

impl State {
  fn new() -> Self {
    Self {
      next_id: 2,
      next_seq: 1,
      ..Self::default()
    }
  }

  fn assert_open(&self) -> Result<(), StorageError> {
    if self.closed {
      return Err(failure("MemoryStorage is closed"));
    }
    Ok(())
  }

  fn register_record(&mut self, id: u64, table: TableName) {
    self.record_types.insert(id, table);
    self.next_id = self.next_id.max(id + 1);
  }

  fn resolve_document_copies(
    &self,
    writes: Vec<StorageWrite>,
  ) -> Result<(Vec<StorageWrite>, Vec<bool>), StorageError> {
    if !writes
      .iter()
      .any(|write| matches!(write, StorageWrite::DocumentCopy { .. }))
    {
      return Ok((writes, Vec::new()));
    }
    let mut changed_document_ids = BTreeSet::new();
    for write in &writes {
      match write {
        StorageWrite::DocumentCreate { record, .. } | StorageWrite::DocumentCopy { record, .. } => {
          changed_document_ids.insert(record.id);
        }
        StorageWrite::DocumentChange { id, .. } | StorageWrite::DocumentRetire { id } => {
          changed_document_ids.insert(*id);
        }
        StorageWrite::Conversation { .. }
        | StorageWrite::Entry { .. }
        | StorageWrite::Task { .. }
        | StorageWrite::Submission { .. } => {}
      }
    }
    let mut resolved_copies = vec![false; writes.len()];
    let resolved = writes
      .into_iter()
      .enumerate()
      .map(|(index, write)| {
        let StorageWrite::DocumentCopy { record, source } = write else {
          return Ok(write);
        };
        resolved_copies[index] = true;
        let id = record.id;
        let resolved = (|| -> Result<StorageWrite, StorageError> {
          if changed_document_ids.contains(&source.id) {
            return Err(failure(format!(
              "Fork source document {} is changed in the copy batch",
              source.id
            )));
          }
          let stored =
            checked_copy_source(source.id, materialize(self, source.id, source.at)?, &record)
              .map_err(failure)?;
          Ok(StorageWrite::DocumentCreate {
            record,
            content: DocumentBase {
              version: stored.version,
              value: stored.value,
            },
          })
        })();
        resolved
          .map_err(|error| failure_with_cause(format!("Document copy {id} was rejected"), error))
      })
      .collect::<Result<_, _>>()?;
    Ok((resolved, resolved_copies))
  }

  fn check_global_ids(&self, writes: &[StorageWrite]) -> Result<(), StorageError> {
    const LINEAR_LIMIT: usize = 8;
    fn identity(write: &StorageWrite) -> Option<(TableName, u64)> {
      Some(match write {
        StorageWrite::DocumentChange { .. } | StorageWrite::DocumentRetire { .. } => return None,
        StorageWrite::Conversation { value } => (TableName::Conversation, value.id.get()),
        StorageWrite::Entry { value } => (TableName::Entry, value.id.get()),
        StorageWrite::Task { value } => (TableName::Task, value.id.get()),
        StorageWrite::Submission { value } => (TableName::Submission, value.id.get()),
        StorageWrite::DocumentCreate { record, .. } | StorageWrite::DocumentCopy { record, .. } => {
          (TableName::Document, record.id.get())
        }
      })
    }

    let mut claimed = None;
    for (index, write) in writes.iter().enumerate() {
      let Some((table, id)) = identity(write) else {
        continue;
      };
      let replaceable = matches!(table, TableName::Task | TableName::Submission);
      let conflicts = |existing: &TableName| !replaceable || *existing != table;
      if let Some(existing) = self.record_types.get(&id) {
        if conflicts(existing) {
          return Err(failure(format!("ID {id} already belongs to {existing}")));
        }
        continue;
      }
      let earlier = if writes.len() <= LINEAR_LIMIT {
        writes[..index]
          .iter()
          .filter_map(identity)
          .find_map(|(table, other)| (other == id).then_some(table))
      } else {
        claimed
          .get_or_insert_with(|| HashMap::with_capacity(writes.len() - index))
          .insert(id, table)
      };
      if earlier.as_ref().is_some_and(conflicts) {
        let reason = if replaceable {
          "as two record types"
        } else {
          "more than once"
        };
        return Err(failure(format!("ID {id} is written {reason}")));
      }
    }
    Ok(())
  }

  fn check_document_actions(&self, actions: &DocumentActions) -> Result<(), StorageError> {
    let mut live_counts: HashMap<DocumentAddress, i64> = HashMap::new();
    for (id, action) in actions {
      let existing = self.documents.get(&id.get());
      let key = match (&action.create, existing) {
        (Some(create), None) => record_address(create),
        (None, Some(existing)) => {
          if existing.record.retired_at.is_some() {
            return Err(failure(format!("Document {id} is retired")));
          }
          record_address(&existing.record)
        }
        (None, None) => return Err(failure(format!("Unknown document: {id}"))),
        (Some(_), Some(_)) => return Err(failure(format!("Document {id} already exists"))),
      };
      if let Some(DocumentContent::Delta(delta)) = &action.content {
        let Some(previous) = existing.and_then(|existing| existing.revisions.last()) else {
          return Err(failure(format!("Document {id} delta has no base")));
        };
        if previous.content.version() != delta.version {
          return Err(failure(format!(
            "Document {id} version transition requires a base"
          )));
        }
      }

      let current_id = self
        .document_addresses
        .get(&key)
        .and_then(|address| address.current_id);
      let live = live_counts
        .entry(key)
        .or_insert_with(|| i64::from(current_id.is_some()));
      let retires_current = action.retire && current_id == Some(id.get());
      *live += i64::from(action.makes_current()) - i64::from(retires_current);
    }
    if live_counts.values().any(|live| *live > 1) {
      return Err(failure(
        "Document address already has a current incarnation",
      ));
    }
    Ok(())
  }

  fn apply_prepared_commit(
    &mut self,
    prepared: impl IntoIterator<Item = StorageWrite>,
    document_actions: &DocumentActions,
    seq: Seq,
  ) {
    for write in prepared {
      match write {
        StorageWrite::Conversation { value } => {
          let id = value.id.get();
          self.register_record(id, TableName::Conversation);
          self.conversations.insert(id, value);
          self.conversation_ids.insert(id);
          if let Some(owner) = value.owner {
            self
              .conversation_ids_by_owner_conversation
              .entry(owner.conversation_id.get())
              .or_default()
              .insert(id);
            self
              .conversation_ids_by_owner_task
              .entry(owner.task_id.get())
              .or_default()
              .insert(id);
          }
        }
        StorageWrite::Entry { value } => {
          let id = value.id.get();
          self.register_record(id, TableName::Entry);
          self.entry_commit_seqs.insert(id, seq);
          self
            .entry_ids
            .entry(value.conversation_id.get())
            .or_default()
            .insert(id);
          if value.head.is_some() {
            self
              .head_entry_ids
              .entry(value.conversation_id.get())
              .or_default()
              .insert(id);
          }
          self.entries.insert(id, value);
        }
        StorageWrite::Task { value } => {
          let id = value.id.get();
          self.register_record(id, TableName::Task);
          let status = value.state.status() as usize;
          let previous = self.tasks.insert(id, value);
          index_status(
            &mut self.task_ids,
            &mut self.task_ids_by_status,
            id,
            previous.map(|task| task.state.status() as usize),
            status,
          );
        }
        StorageWrite::Submission { value } => self.apply_submission(value),
        StorageWrite::DocumentCopy { .. } => {
          unreachable!("prepare_commit resolves every document copy into a creation")
        }
        StorageWrite::DocumentCreate { .. }
        | StorageWrite::DocumentChange { .. }
        | StorageWrite::DocumentRetire { .. } => {}
      }
    }
    self.apply_document_actions(document_actions, seq, false);
    self.next_seq = seq.get() + 1;
  }

  fn apply_submission(&mut self, value: SubmissionRecord) {
    let id = value.id.get();
    self.register_record(id, TableName::Submission);
    let status = value.state.status() as usize;
    let conversation_id = value.conversation_id.get();
    let request_id = value.request_id.clone();
    let previous = self.submissions.insert(id, value);
    index_status(
      &mut self.submission_ids,
      &mut self.submission_ids_by_status,
      id,
      previous
        .as_ref()
        .map(|record| record.state.status() as usize),
      status,
    );
    if let Some(SubmissionRecord {
      request_id: Some(request_id),
      conversation_id,
      ..
    }) = previous
    {
      let conversation = conversation_id.get();
      if let Some(requests) = self
        .submission_ids_by_request
        .get_mut(&conversation)
        .filter(|requests| requests.get(&request_id) == Some(&id))
      {
        requests.remove(&request_id);
        if requests.is_empty() {
          self.submission_ids_by_request.remove(&conversation);
        }
      }
    }
    if let Some(request_id) = request_id {
      self
        .submission_ids_by_request
        .entry(conversation_id)
        .or_default()
        .insert(request_id, id);
    }
  }

  fn apply_document_actions(&mut self, actions: &DocumentActions, seq: Seq, snapshot: bool) {
    for (id, action) in actions {
      let id = id.get();
      if let Some(create) = &action.create {
        let record = DocumentRecord::from_create(create.clone(), seq);
        let content = action.content.clone().expect("a creation carries its base");
        let scope = record.scope.scope();
        let key = record_address(&record);
        self.register_record(id, TableName::Document);
        self.documents.insert(
          id,
          StoredDocumentState {
            record,
            revisions: vec![DocumentRevision { content, seq }],
          },
        );
        let address = self.document_addresses.entry(key).or_default();
        address.ids.insert(id);
        if action.makes_current() {
          address.current_id = Some(id);
        }
        self
          .document_ids_by_scope
          .entry(scope)
          .or_default()
          .insert(id);
      } else if let Some(content) = &action.content {
        let stored = self.documents.get_mut(&id).expect("checked document");
        let revision = DocumentRevision {
          content: content.clone(),
          seq,
        };
        if matches!(content, DocumentContent::Base(_))
          && (snapshot || is_current_only(stored.record.scope))
        {
          stored.revisions = vec![revision];
        } else {
          stored.revisions.push(revision);
        }
      }

      if action.retire {
        let stored = self.documents.get_mut(&id).expect("checked document");
        stored.record.retired_at = Some(seq);
        if snapshot || is_current_only(stored.record.scope) {
          stored.revisions.clear();
        }
        let key = record_address(&stored.record);
        let address = self
          .document_addresses
          .get_mut(&key)
          .expect("indexed address");
        if address.current_id == Some(id) {
          address.current_id = None;
        }
      }
    }
  }
}

fn prepare_document_actions(writes: &[StorageWrite]) -> Result<DocumentActions, StorageError> {
  let mut actions = DocumentActions::new();
  for write in writes {
    let (id, create, content) = match write {
      StorageWrite::DocumentCreate { record, content } => (
        record.id,
        Some(record.clone()),
        Some(DocumentContent::Base(content.clone())),
      ),
      StorageWrite::DocumentChange { id, content } => (*id, None, Some(content.clone())),
      StorageWrite::DocumentRetire { id } => (*id, None, None),
      StorageWrite::Conversation { .. }
      | StorageWrite::Entry { .. }
      | StorageWrite::Task { .. }
      | StorageWrite::Submission { .. }
      | StorageWrite::DocumentCopy { .. } => continue,
    };
    let action = actions.entry(id).or_default();
    if let Some(content) = content {
      if action.content.is_some() {
        return Err(failure(format!(
          "Document {id} has more than one content command"
        )));
      }
      action.create = create;
      action.content = Some(content);
    } else {
      if action.retire {
        return Err(failure(format!("Document {id} is retired more than once")));
      }
      action.retire = true;
    }
  }
  Ok(actions)
}

#[derive(Debug)]
pub struct PreparedMemoryCommit {
  state: Arc<Mutex<State>>,
  seq: Seq,
  writes: Vec<StorageWrite>,
  resolved_copies: Vec<bool>,
  document_actions: DocumentActions,
  applied: AtomicBool,
}

impl PreparedMemoryCommit {
  #[must_use]
  pub fn seq(&self) -> Seq {
    self.seq
  }

  #[must_use]
  pub fn writes(&self) -> &[StorageWrite] {
    &self.writes
  }

  pub(crate) fn into_writes(self) -> Vec<StorageWrite> {
    self.writes
  }

  #[must_use]
  pub fn is_resolved_copy(&self, index: usize) -> bool {
    self.resolved_copies.get(index).copied().unwrap_or(false)
  }

  pub fn apply(&self) -> Seq {
    if !self.applied.swap(true, Ordering::AcqRel) {
      let records = self.writes.iter().filter(|write| {
        !matches!(
          write,
          StorageWrite::DocumentCreate { .. }
            | StorageWrite::DocumentChange { .. }
            | StorageWrite::DocumentRetire { .. }
        )
      });
      lock_state(&self.state).apply_prepared_commit(
        records.cloned(),
        &self.document_actions,
        self.seq,
      );
    }
    self.seq
  }

  pub(super) fn apply_owned(self) -> Seq {
    if !self.applied.into_inner() {
      lock_state(&self.state).apply_prepared_commit(self.writes, &self.document_actions, self.seq);
    }
    self.seq
  }

  pub(super) fn apply_snapshot(self) {
    let mut state = lock_state(&self.state);
    for write in self.writes {
      match write {
        StorageWrite::Conversation { value } => {
          state.register_record(value.id.get(), TableName::Conversation);
        }
        StorageWrite::Entry { value } => state.register_record(value.id.get(), TableName::Entry),
        StorageWrite::Task { value } => state.register_record(value.id.get(), TableName::Task),
        StorageWrite::Submission { value } => {
          state.register_record(value.id.get(), TableName::Submission);
        }
        StorageWrite::DocumentCreate { .. }
        | StorageWrite::DocumentChange { .. }
        | StorageWrite::DocumentCopy { .. }
        | StorageWrite::DocumentRetire { .. } => {}
      }
    }
    state.apply_document_actions(&self.document_actions, self.seq, true);
    state.next_seq = self.seq.get() + 1;
  }
}

#[derive(Clone, Debug)]
pub struct MemoryStorage {
  state: Arc<Mutex<State>>,
}

impl Default for MemoryStorage {
  fn default() -> Self {
    Self::new()
  }
}

fn stored_entry(state: &State, id: EntryId, entry: &EntryRecord) -> StoredEntry {
  StoredEntry {
    entry: entry.clone(),
    commit_seq: state.entry_commit_seqs[&id.get()],
  }
}

impl MemoryStorage {
  #[must_use]
  pub fn new() -> Self {
    Self {
      state: Arc::new(Mutex::new(State::new())),
    }
  }

  fn read<T>(
    &self,
    read: impl FnOnce(&State) -> Result<T, StorageError>,
  ) -> Result<T, StorageError> {
    let state = lock_state(&self.state);
    state.assert_open()?;
    read(&state)
  }

  /// # Errors
  pub fn prepare_commit(
    &self,
    writes: &[StorageWrite],
    seq: Option<Seq>,
  ) -> Result<PreparedMemoryCommit, StorageError> {
    self.prepare_commit_owned(writes.to_vec(), seq)
  }

  pub(crate) fn prepare_commit_owned(
    &self,
    writes: Vec<StorageWrite>,
    seq: Option<Seq>,
  ) -> Result<PreparedMemoryCommit, StorageError> {
    let state = lock_state(&self.state);
    state.assert_open()?;
    let seq = seq.unwrap_or_else(|| Seq::from_number(state.next_seq));
    if id_number(seq.get()) > MAX_SAFE_INTEGER || seq.get() < state.next_seq {
      return Err(failure(format!(
        "Commit sequence {seq} does not strictly increase"
      )));
    }
    let (writes, resolved_copies) = state.resolve_document_copies(writes)?;
    state.check_global_ids(&writes)?;
    let document_actions = prepare_document_actions(&writes)?;
    state.check_document_actions(&document_actions)?;
    Ok(PreparedMemoryCommit {
      state: Arc::clone(&self.state),
      seq,
      writes,
      resolved_copies,
      document_actions,
      applied: AtomicBool::new(false),
    })
  }

  fn scan_conversations_now(
    &self,
    query: &ConversationQuery,
    limit: usize,
    cursor: Option<&Cursor>,
  ) -> Result<Page<ConversationRecord>, StorageError> {
    self.read(|state| {
      let empty = BTreeSet::new();
      let ids = if let Some(task_id) = query.owner_task_id {
        state
          .conversation_ids_by_owner_task
          .get(&task_id.get())
          .unwrap_or(&empty)
      } else if let Some(conversation_id) = query.owner_conversation_id {
        state
          .conversation_ids_by_owner_conversation
          .get(&conversation_id.get())
          .unwrap_or(&empty)
      } else {
        &state.conversation_ids
      };
      let start = scan_start(query.order, cursor, ScanOrder::Ascending)?;
      Ok(scan_page(ids, start, limit, |id| {
        let value = &state.conversations[&id];
        query
          .owner_conversation_id
          .is_none_or(|owner_id| {
            value
              .owner
              .is_some_and(|owner| owner.conversation_id == owner_id)
          })
          .then_some(value)
      }))
    })
  }

  fn entry_in_now(
    &self,
    conversation_id: ConversationId,
    id: EntryId,
  ) -> Result<Option<StoredEntry>, StorageError> {
    self.read(|state| {
      let bound = id_number(id.get());
      let mut entries = descending_entries(state, &state.entry_ids, conversation_id, bound, bound)?;
      Ok(entries.next().map(|entry| stored_entry(state, id, entry)))
    })
  }

  fn find_latest_head_marker_now(
    &self,
    conversation_id: ConversationId,
    at_or_before_entry_id: Option<EntryId>,
  ) -> Result<Option<EntryRecord>, StorageError> {
    self.read(|state| {
      let upper = at_or_before_entry_id.map_or(f64::INFINITY, |id| id_number(id.get()));
      let mut heads = descending_entries(
        state,
        &state.head_entry_ids,
        conversation_id,
        f64::NEG_INFINITY,
        upper,
      )?;
      Ok(heads.next().cloned())
    })
  }

  fn scan_entries_now(
    &self,
    query: &EntryQuery,
    limit: usize,
    cursor: Option<&Cursor>,
  ) -> Result<Page<EntryRecord>, StorageError> {
    self.read(|state| {
      let ScanStart { order, after } = scan_start(query.order, cursor, ScanOrder::Descending)?;
      let max_bound = query
        .max_entry_id
        .map_or(f64::INFINITY, |id| id_number(id.get()));
      let min_bound = query
        .min_entry_id
        .map_or(f64::NEG_INFINITY, |id| id_number(id.get()));
      #[expect(clippy::cast_precision_loss, reason = "cursor IDs are safe integers")]
      let after = after.map(|after| after as f64);
      let conversation = query.conversation_id;
      Ok(match order {
        ScanOrder::Descending => {
          let max_entry_id = after.map_or(max_bound, |after| max_bound.min(after - 1.0));
          let entries = descending_entries(
            state,
            &state.entry_ids,
            conversation,
            min_bound,
            max_entry_id,
          )?;
          page(entries, limit, order)
        }
        ScanOrder::Ascending => {
          let min_entry_id = after.map_or(min_bound, |after| min_bound.max(after + 1.0));
          #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a positive bound; above every ID it selects nothing"
          )]
          let lower = min_entry_id.max(0.0).ceil() as u64;
          let chain = segments(state, conversation, min_entry_id, max_bound)?;
          let entries = chain
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .flat_map(|(segment, upper)| {
              state
                .entry_ids
                .get(&segment)
                .into_iter()
                .flat_map(move |ids| ids.range(lower..))
                .take_while(move |&&id| id_number(id) <= upper)
                .map(|id| &state.entries[id])
            });
          page(entries, limit, order)
        }
      })
    })
  }

  fn scan_tasks_now(
    &self,
    query: &TaskQuery,
    limit: usize,
    cursor: Option<&Cursor>,
  ) -> Result<Page<AnyTaskRecord>, StorageError> {
    self.read(|state| {
      let start = scan_start(query.order, cursor, ScanOrder::Ascending)?;
      let ids = query.status.map_or(&state.task_ids, |status| {
        &state.task_ids_by_status[status as usize]
      });
      Ok(scan_page(ids, start, limit, |id| {
        let value = &state.tasks[&id];
        (query
          .conversation_id
          .is_none_or(|owner| value.conversation_id == owner)
          && query.kind.as_ref().is_none_or(|kind| value.kind == *kind)
          && query
            .abort_requested
            .is_none_or(|requested| value.abort_requested == requested)
          && query
            .background
            .is_none_or(|background| value.background == background))
        .then_some(value)
      }))
    })
  }

  fn scan_submissions_now(
    &self,
    query: &SubmissionQuery,
    limit: usize,
    cursor: Option<&Cursor>,
  ) -> Result<Page<SubmissionRecord>, StorageError> {
    self.read(|state| {
      let start = scan_start(query.order, cursor, ScanOrder::Ascending)?;
      let ids = query.status.map_or(&state.submission_ids, |status| {
        &state.submission_ids_by_status[status as usize]
      });
      Ok(scan_page(ids, start, limit, |id| {
        let value = &state.submissions[&id];
        query
          .conversation_id
          .is_none_or(|owner| value.conversation_id == owner)
          .then_some(value)
      }))
    })
  }

  fn find_document_now(
    &self,
    address: &DocumentAddress,
    at: DocumentPoint,
  ) -> Result<Option<DocumentRecord>, StorageError> {
    self.read(|state| {
      let index = state.document_addresses.get(address);
      if at == DocumentPoint::Current {
        return Ok(
          index
            .and_then(|index| index.current_id)
            .map(|id| state.documents[&id].record.clone()),
        );
      }
      Ok(index.and_then(|index| {
        index
          .ids
          .iter()
          .map(|id| &state.documents[id].record)
          .find(|record| is_alive_at(record, at))
          .cloned()
      }))
    })
  }

  fn scan_documents_now(
    &self,
    query: &DocumentQuery,
    limit: usize,
    cursor: Option<&Cursor>,
  ) -> Result<Page<DocumentRecord>, StorageError> {
    self.read(|state| {
      let empty = BTreeSet::new();
      let ids = state
        .document_ids_by_scope
        .get(&query.scope)
        .unwrap_or(&empty);
      let after = cursor_id(cursor)?;
      let records = ids_after(ids, after)
        .map(|id| &state.documents[&id].record)
        .filter(|record| {
          query.kind.as_ref().is_none_or(|kind| record.kind == *kind)
            && is_alive_at(record, query.at)
        });
      Ok(page(records, limit, ScanOrder::Ascending))
    })
  }
}

fn ready<'a, T: Send + 'a>(
  result: Result<T, StorageError>,
) -> BoxFuture<'a, Result<T, StorageError>> {
  Box::pin(std::future::ready(result))
}

fn lock_state(state: &Mutex<State>) -> MutexGuard<'_, State> {
  state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Storage for MemoryStorage {
  fn commit<'a>(
    &'a self,
    writes: &'a [StorageWrite],
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Seq, StorageError>> {
    ready(
      self
        .prepare_commit(writes, None)
        .map(PreparedMemoryCommit::apply_owned),
    )
  }

  fn mint_id(&self) -> BoxFuture<'_, Result<u64, StorageError>> {
    let mut state = lock_state(&self.state);
    let result = state.assert_open().and_then(|()| {
      if id_number(state.next_id) > MAX_SAFE_INTEGER {
        return Err(failure("ID space is exhausted"));
      }
      let id = state.next_id;
      state.next_id += 1;
      Ok(id)
    });
    drop(state);
    ready(result)
  }

  fn conversation<'a>(
    &'a self,
    id: ConversationId,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<ConversationRecord>, StorageError>> {
    ready(self.read(|state| Ok(state.conversations.get(&id.get()).copied())))
  }

  fn scan_conversations<'a>(
    &'a self,
    query: &'a ConversationQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<ConversationRecord>, StorageError>> {
    ready(self.scan_conversations_now(query, limit, cursor))
  }

  fn entry<'a>(
    &'a self,
    id: EntryId,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<StoredEntry>, StorageError>> {
    ready(self.read(|state| {
      Ok(
        state
          .entries
          .get(&id.get())
          .map(|entry| stored_entry(state, id, entry)),
      )
    }))
  }

  fn entry_in<'a>(
    &'a self,
    conversation_id: ConversationId,
    id: EntryId,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<StoredEntry>, StorageError>> {
    ready(self.entry_in_now(conversation_id, id))
  }

  fn find_latest_head_marker<'a>(
    &'a self,
    conversation_id: ConversationId,
    at_or_before_entry_id: Option<EntryId>,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<EntryRecord>, StorageError>> {
    ready(self.find_latest_head_marker_now(conversation_id, at_or_before_entry_id))
  }

  fn scan_entries<'a>(
    &'a self,
    query: &'a EntryQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<EntryRecord>, StorageError>> {
    ready(self.scan_entries_now(query, limit, cursor))
  }

  fn task<'a>(
    &'a self,
    id: TaskId,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<AnyTaskRecord>, StorageError>> {
    ready(self.read(|state| Ok(state.tasks.get(&id.get()).cloned())))
  }

  fn scan_tasks<'a>(
    &'a self,
    query: &'a TaskQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<AnyTaskRecord>, StorageError>> {
    ready(self.scan_tasks_now(query, limit, cursor))
  }

  fn submission<'a>(
    &'a self,
    id: SubmissionId,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<SubmissionRecord>, StorageError>> {
    ready(self.read(|state| Ok(state.submissions.get(&id.get()).cloned())))
  }

  fn scan_submissions<'a>(
    &'a self,
    query: &'a SubmissionQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<SubmissionRecord>, StorageError>> {
    ready(self.scan_submissions_now(query, limit, cursor))
  }

  fn submission_by_request<'a>(
    &'a self,
    conversation_id: ConversationId,
    request_id: &'a str,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<SubmissionRecord>, StorageError>> {
    ready(self.read(|state| {
      Ok(
        state
          .submission_ids_by_request
          .get(&conversation_id.get())
          .and_then(|requests| requests.get(request_id))
          .map(|id| state.submissions[id].clone()),
      )
    }))
  }

  fn find_document<'a>(
    &'a self,
    address: &'a DocumentAddress,
    at: DocumentPoint,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<DocumentRecord>, StorageError>> {
    ready(self.find_document_now(address, at))
  }

  fn document<'a>(
    &'a self,
    id: DocumentId,
    at: DocumentPoint,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<StoredDocument>, StorageError>> {
    ready(self.read(|state| materialize(state, id, at)))
  }

  fn scan_documents<'a>(
    &'a self,
    query: &'a DocumentQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    _cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<DocumentRecord>, StorageError>> {
    ready(self.scan_documents_now(query, limit, cursor))
  }

  fn close<'a>(&'a self, _cx: &'a Context) -> BoxFuture<'a, Result<(), StorageError>> {
    lock_state(&self.state).closed = true;
    ready(Ok(()))
  }
}

#[cfg(test)]
impl MemoryStorage {
  pub(crate) fn reopen(&self) {
    lock_state(&self.state).closed = false;
  }
}
