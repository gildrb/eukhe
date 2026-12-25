use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eukhe_chord::context::Context;
use eukhe_chord::delta::{track, Change, Draft, Op, Prepared, Tracker};
use eukhe_chord::json::{JsonObject, JsonValue};
use futures::future::{BoxFuture, FutureExt, Shared};
use indexmap::IndexMap;
use tokio::sync::watch;

use crate::documents::{
  address_id, check_record_scope, check_record_version, document_create,
  materialize_document_value, resolve_token_address, AnyDocDefinition, DocToken, FamilyDocToken,
  ResolvedAddress, SingletonDocToken,
};
use crate::entries::Entry;
use crate::errors::{ReadAfterWrite, StorageError};
use crate::storage::{checked_copy_source, record_address};
use crate::types::{
  AnyTaskRecord, CheckpointInfo, ConversationId, ConversationOwner, ConversationOwnership,
  ConversationParent, ConversationQuery, ConversationRecord, Cursor, DocumentAddress, DocumentBase,
  DocumentCommitChange, DocumentContent, DocumentCopySource, DocumentCreate, DocumentFork,
  DocumentId, DocumentIdentity, DocumentPoint, DocumentQuery, DocumentRecord, DocumentRecordScope,
  DocumentScope, DurableId, EntryData, EntryDraft, EntryHead, EntryId, EntryQuery, EntryRecord,
  Page, Seq, Storage, StorageWrite, SubmissionCreate, SubmissionId, SubmissionRecord,
  SubmissionSettlement, TaskId, TaskOptions, TaskOwnership, TaskQuery, TaskState, TaskStatus,
  TypedEntry, TypedEntryDraft, ROOT_CONVERSATION_ID,
};

use super::error::{SessionError, SessionResult};
use super::forks::prepare_fork_document_copies;
use super::observation::Ops;
use super::plans::{
  apply_submission_change, plan_document, publishes, DocumentPlan, PlanRecord, SubmissionChange,
};

pub trait TaskDefinitionRef: Send + Sync {
  fn name(&self) -> &str;
  fn version(&self) -> u64;
  /// # Errors
  fn initial(&self, input: &JsonValue) -> SessionResult<JsonValue>;
}

const INTERNAL_SCAN_PAGE_SIZE: usize = 256;

fn empty_operations() -> Ops {
  Arc::from(Vec::<Op>::new())
}

pub(crate) struct LoadedDocument {
  pub(crate) address_id: String,
  pub(crate) record: DocumentRecord,
  stored_version: AtomicU64,
  pub(crate) value_version: u64,
  deltas_since_base: AtomicU64,
  pub(crate) tracker: Tracker,
}

impl LoadedDocument {
  pub(crate) fn new(
    address_id: String,
    record: DocumentRecord,
    stored_version: u64,
    value_version: u64,
    deltas_since_base: u64,
    tracker: Tracker,
  ) -> Self {
    Self {
      address_id,
      record,
      stored_version: AtomicU64::new(stored_version),
      value_version,
      deltas_since_base: AtomicU64::new(deltas_since_base),
      tracker,
    }
  }

  pub(crate) fn stored_version(&self) -> u64 {
    self.stored_version.load(Ordering::Relaxed)
  }

  pub(crate) fn deltas_since_base(&self) -> u64 {
    self.deltas_since_base.load(Ordering::Relaxed)
  }

  pub(super) fn check_definition(&self, definition: &Definition) -> SessionResult<()> {
    check_record_scope(definition.as_ref(), &self.record)?;
    check_record_version(definition.as_ref(), &self.record, self.stored_version())?;
    Ok(())
  }

  pub(crate) fn value(&self) -> Arc<JsonObject> {
    object_value(&self.tracker.value())
  }
}

pub(crate) fn object_value(value: &JsonValue) -> Arc<JsonObject> {
  let JsonValue::Object(object) = value else {
    unreachable!("document trackers are created from JSON objects");
  };
  Arc::clone(object)
}

pub(crate) type Definition = Arc<dyn AnyDocDefinition>;

pub(crate) trait TransactionHost: Send + Sync {
  fn storage(&self) -> &Arc<dyn Storage>;
  fn now(&self) -> f64;
  fn cached(&self, address_id: &str) -> Option<Arc<LoadedDocument>>;
  fn load(
    &self,
    definition: Definition,
    address_id: String,
    address: DocumentAddress,
    cx: Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<LoadedDocument>>>>;
  fn install(&self, document: LoadedDocument);
  fn touch(&self, address_id: &str);
  fn evict(&self, address_id: &str, record_id: DocumentId);
  fn conversation_created(
    &self,
    tx: Tx,
    record: ConversationRecord,
  ) -> BoxFuture<'static, SessionResult<()>>;
}

type TaskRead = Shared<BoxFuture<'static, SessionResult<Option<AnyTaskRecord>>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskWriteKind {
  Create,
  Replace,
}

#[derive(Default)]
struct TransactionTask {
  committed_read: Option<TaskRead>,
  write: Option<(TaskWriteKind, AnyTaskRecord)>,
  publication_conversation_id: Option<ConversationId>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TransactionScope {
  pub conversation_id: Option<ConversationId>,
  pub task_id: Option<TaskId>,
}

#[derive(Clone)]
pub(super) enum DocumentTarget {
  Loaded(Arc<LoadedDocument>),
  Created {
    record: DocumentCreate,
    version: u64,
    tracker: Tracker,
  },
  ForkCopy {
    record: DocumentCreate,
    source: DocumentCopySource,
  },
  RetireOnly(DocumentRecord),
}

type DraftFuture = Shared<BoxFuture<'static, SessionResult<Draft>>>;

pub(super) struct DocumentEntry {
  pub(super) address_id: String,
  pub(super) address: DocumentAddress,
  pub(super) definition: Option<Definition>,
  pub(super) draft: Option<DraftFuture>,
  pub(super) target: Option<DocumentTarget>,
  pub(super) change: Option<Change>,
  pub(super) prepared: Option<Prepared>,
  pub(super) retire_on_commit: bool,
}

impl DocumentEntry {
  fn pending(resolved: ResolvedAddress, definition: &Definition) -> Self {
    Self {
      address_id: resolved.id,
      address: resolved.address,
      definition: Some(definition.clone()),
      draft: None,
      target: None,
      change: None,
      prepared: None,
      retire_on_commit: false,
    }
  }

  fn begin(&mut self, target: DocumentTarget, change: Change) -> SessionResult<Draft> {
    self.target = Some(target);
    self.change.insert(change).state().map_err(Into::into)
  }
}

#[derive(Default)]
struct TxState {
  sealed: bool,
  has_table_write: bool,
  writes: Vec<StorageWrite>,
  created_conversation_ids: HashSet<ConversationId>,
  fork_source_conversation_ids: HashSet<ConversationId>,
  fork_source_document_ids: HashSet<DocumentId>,
  tasks: IndexMap<TaskId, TransactionTask>,
  submissions: Vec<(SubmissionId, SubmissionRecord)>,
  submission_changes: Vec<(SubmissionId, SubmissionChange)>,
  plans: Vec<DocumentPlan>,
  documents: Vec<DocumentEntry>,
  latest_document_by_address: HashMap<String, usize>,
}

impl TxState {
  fn task_entry(&mut self, id: TaskId) -> &mut TransactionTask {
    self.tasks.entry(id).or_default()
  }

  fn stage_document(&mut self, entry: DocumentEntry) -> usize {
    let index = self.documents.len();
    self
      .latest_document_by_address
      .insert(entry.address_id.clone(), index);
    self.documents.push(entry);
    index
  }

  fn abort_changes(&self) {
    self
      .documents
      .iter()
      .filter_map(|document| document.change.as_ref())
      .for_each(Change::abort);
  }

  fn assert_open(&self) -> SessionResult<()> {
    if self.sealed {
      return Err(SessionError::error("Transaction has settled"));
    }
    Ok(())
  }
}

struct TxInner {
  host: Arc<dyn TransactionHost>,
  context: Context,
  scope: TransactionScope,
  state: Mutex<TxState>,
  pending: watch::Sender<usize>,
}

#[derive(Clone)]
pub struct Tx {
  inner: Arc<TxInner>,
}

impl std::fmt::Debug for Tx {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter.debug_struct("Tx").finish_non_exhaustive()
  }
}

pub type TxFuture<T> = BoxFuture<'static, SessionResult<T>>;

fn rejected<T: Send + 'static>(error: SessionError) -> TxFuture<T> {
  futures::future::ready(Err(error)).boxed()
}

impl Tx {
  pub(crate) fn new(
    host: Arc<dyn TransactionHost>,
    context: Context,
    scope: TransactionScope,
  ) -> Self {
    let (pending, _) = watch::channel(0);
    Self {
      inner: Arc::new(TxInner {
        host,
        context,
        scope,
        state: Mutex::new(TxState::default()),
        pending,
      }),
    }
  }

  fn lock(&self) -> MutexGuard<'_, TxState> {
    self
      .inner
      .state
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
  }

  fn storage(&self) -> Arc<dyn Storage> {
    Arc::clone(self.inner.host.storage())
  }

  fn context(&self) -> &Context {
    &self.inner.context
  }

  fn lock_open(&self) -> SessionResult<MutexGuard<'_, TxState>> {
    let state = self.lock();
    state.assert_open()?;
    Ok(state)
  }

  async fn mint_open<I: DurableId>(&self) -> SessionResult<I> {
    let number = self.storage().mint_id().await?;
    self.assert_open()?;
    Ok(I::from_number(number))
  }

  fn assert_open(&self) -> SessionResult<()> {
    self.lock().assert_open()
  }

  fn track<T: Send + 'static>(
    &self,
    operation: impl Future<Output = SessionResult<T>> + Send + 'static,
  ) -> TxFuture<T> {
    self.inner.pending.send_modify(|count| *count += 1);
    let inner = Arc::clone(&self.inner);
    let handle = tokio::spawn(async move {
      let result = operation.await;
      inner.pending.send_modify(|count| *count -= 1);
      result
    });
    async move { join(handle).await }.boxed()
  }

  async fn drain_pending(&self) {
    let mut receiver = self.inner.pending.subscribe();
    let _ = receiver.wait_for(|count| *count == 0).await;
  }

  fn read<T: Send + 'static>(
    &self,
    method: &'static str,
    read: impl Future<Output = SessionResult<T>> + Send + 'static,
  ) -> TxFuture<T> {
    {
      let state = self.lock();
      if let Err(error) = state.assert_open() {
        return rejected(error);
      }
      if state.has_table_write {
        return rejected(ReadAfterWrite::new(method).into());
      }
    }
    self.track(read)
  }

  fn storage_read<T: Send + 'static, F>(
    &self,
    method: &'static str,
    query: impl FnOnce(Arc<dyn Storage>, Context) -> F,
  ) -> TxFuture<T>
  where
    F: Future<Output = Result<T, StorageError>> + Send + 'static,
  {
    let read = query(self.storage(), self.context().clone());
    self.read(
      method,
      async move { read.await.map_err(SessionError::from) },
    )
  }

  fn table_write(&self) -> SessionResult<MutexGuard<'_, TxState>> {
    let mut state = self.lock_open()?;
    state.has_table_write = true;
    Ok(state)
  }

  fn write<T: Send + 'static>(
    &self,
    write: impl Future<Output = SessionResult<T>> + Send + 'static,
  ) -> TxFuture<T> {
    if let Err(error) = self.table_write() {
      return rejected(error);
    }
    self.track(write)
  }

  pub fn conversation(&self, id: ConversationId) -> TxFuture<Option<ConversationRecord>> {
    self.storage_read("conversation", move |storage, cx| async move {
      storage.conversation(id, &cx).await
    })
  }

  pub fn entry(&self, id: EntryId) -> TxFuture<Option<EntryRecord>> {
    self.storage_read("entry", move |storage, cx| async move {
      storage
        .entry(id, &cx)
        .await
        .map(|row| row.map(|stored| stored.entry))
    })
  }

  #[must_use]
  pub fn typed_entry<D>(&self, token: &Entry<D>, id: EntryId) -> TxFuture<Option<TypedEntry<D>>>
  where
    D: EntryData + Send + 'static,
  {
    let (storage, cx, token) = (self.storage(), self.context().clone(), *token);
    self.read("entry", async move {
      storage
        .entry(id, &cx)
        .await?
        .map_or(Ok(None), |stored| token.narrow(stored.entry))
        .map_err(SessionError::from)
    })
  }

  pub fn task(&self, id: TaskId) -> TxFuture<Option<AnyTaskRecord>> {
    let tx = self.clone();
    self.read("task", async move { tx.committed_task(id).await })
  }

  pub fn scan_conversations(
    &self,
    query: ConversationQuery,
    limit: usize,
    cursor: Option<Cursor>,
  ) -> TxFuture<Page<ConversationRecord>> {
    self.storage_read("scanConversations", move |storage, cx| async move {
      storage
        .scan_conversations(&query, limit, cursor.as_ref(), &cx)
        .await
    })
  }

  pub fn scan_entries(
    &self,
    query: EntryQuery,
    limit: usize,
    cursor: Option<Cursor>,
  ) -> TxFuture<Page<EntryRecord>> {
    self.storage_read("scanEntries", move |storage, cx| async move {
      storage
        .scan_entries(&query, limit, cursor.as_ref(), &cx)
        .await
    })
  }

  #[must_use]
  pub fn latest_head_marker(
    &self,
    conversation_id: ConversationId,
  ) -> TxFuture<Option<EntryRecord>> {
    self.storage_read("latestHeadMarker", move |storage, cx| async move {
      storage
        .find_latest_head_marker(conversation_id, None, &cx)
        .await
    })
  }

  pub fn scan_tasks(
    &self,
    query: TaskQuery,
    limit: usize,
    cursor: Option<Cursor>,
  ) -> TxFuture<Page<AnyTaskRecord>> {
    self.storage_read("scanTasks", move |storage, cx| async move {
      storage
        .scan_tasks(&query, limit, cursor.as_ref(), &cx)
        .await
    })
  }

  #[must_use]
  pub fn submission(&self, id: SubmissionId) -> TxFuture<Option<SubmissionRecord>> {
    self.storage_read("submission", move |storage, cx| async move {
      storage.submission(id, &cx).await
    })
  }

  #[must_use]
  pub fn submission_by_request(
    &self,
    conversation_id: ConversationId,
    request_id: String,
  ) -> TxFuture<Option<SubmissionRecord>> {
    self.storage_read("submissionByRequest", move |storage, cx| async move {
      storage
        .submission_by_request(conversation_id, &request_id, &cx)
        .await
    })
  }

  #[must_use]
  pub fn create_conversation(
    &self,
    ownership: ConversationOwnership,
  ) -> TxFuture<ConversationRecord> {
    let tx = self.clone();
    self.write(async move { tx.stage_conversation(None, ownership, None).await })
  }

  #[must_use]
  pub fn create_root_conversation(&self) -> TxFuture<ConversationRecord> {
    let tx = self.clone();
    self.write(async move {
      tx.stage_conversation(
        None,
        ConversationOwnership::Ownerless,
        Some(ROOT_CONVERSATION_ID),
      )
      .await
    })
  }

  #[must_use]
  pub fn fork_conversation(
    &self,
    parent_conversation_id: ConversationId,
    at: EntryId,
    ownership: ConversationOwnership,
  ) -> TxFuture<ConversationRecord> {
    let tx = self.clone();
    self.write(async move {
      tx.stage_conversation(
        Some(ConversationParent {
          conversation_id: parent_conversation_id,
          at,
        }),
        ownership,
        None,
      )
      .await
    })
  }

  async fn stage_conversation(
    &self,
    parent: Option<ConversationParent>,
    ownership: ConversationOwnership,
    reserved_id: Option<ConversationId>,
  ) -> SessionResult<ConversationRecord> {
    let storage = self.storage();
    let id = if let Some(id) = reserved_id {
      id
    } else {
      self.mint_open().await?
    };
    self.assert_open()?;
    let mut owner = None;
    if let ConversationOwnership::Task {
      task_id: owner_task_id,
    } = ownership
    {
      let task = self.current_task(owner_task_id).await?;
      self.assert_open()?;
      let Some(task) = task else {
        return Err(SessionError::error(format!(
          "Conversation owner task {owner_task_id} does not exist"
        )));
      };
      owner = Some(ConversationOwner {
        conversation_id: task.conversation_id,
        task_id: owner_task_id,
      });
    }
    let record = ConversationRecord { id, parent, owner };
    let copies = if let Some(parent) = parent {
      prepare_fork_document_copies(
        storage.as_ref(),
        parent.conversation_id,
        parent.at,
        id,
        self.context(),
      )
      .await?
    } else {
      Vec::new()
    };
    {
      let mut state = self.lock_open()?;
      for copy in copies {
        state.fork_source_document_ids.insert(copy.source.id);
        let address = record_address(&copy.record);
        let entry = DocumentEntry {
          address_id: address_id(&address),
          address,
          definition: None,
          draft: None,
          target: Some(DocumentTarget::ForkCopy {
            record: copy.record,
            source: copy.source,
          }),
          change: None,
          prepared: None,
          retire_on_commit: false,
        };
        state.stage_document(entry);
      }
      state
        .fork_source_conversation_ids
        .extend(parent.map(|parent| parent.conversation_id));
      state.created_conversation_ids.insert(id);
      state
        .writes
        .push(StorageWrite::Conversation { value: record });
    }
    self
      .inner
      .host
      .conversation_created(self.clone(), record)
      .await?;
    self.assert_open()?;
    Ok(record)
  }

  #[must_use]
  pub fn append_entry(
    &self,
    conversation_id: ConversationId,
    value: EntryDraft,
  ) -> TxFuture<EntryRecord> {
    let tx = self.clone();
    self.write(async move {
      tx.require_conversation_open(conversation_id).await?;
      let id: EntryId = tx.mint_open().await?;
      let EntryDraft {
        kind,
        model,
        data,
        head,
        edits,
      } = value;
      let record = EntryRecord {
        model,
        data,
        edits,
        kind,
        id,
        conversation_id,
        head: head.map(|head| {
          if let EntryHead::Entry(entry) = head {
            entry
          } else {
            id
          }
        }),
        by_task_id: tx.inner.scope.task_id,
      };
      tx.lock().writes.push(StorageWrite::Entry {
        value: record.clone(),
      });
      Ok(record)
    })
  }

  #[must_use]
  pub fn append_typed_entry<D>(
    &self,
    token: &Entry<D>,
    conversation_id: ConversationId,
    value: TypedEntryDraft<D>,
  ) -> TxFuture<TypedEntry<D>>
  where
    D: EntryData + Send + 'static,
  {
    let draft = token.draft(&value).map_err(SessionError::from);
    let data = value.data;
    draft.map_or_else(rejected, |draft| {
      let appended = self.append_entry(conversation_id, draft);
      async move { appended.await.map(|entry| TypedEntry::new(entry, data)) }.boxed()
    })
  }

  #[must_use]
  pub fn create_task(
    &self,
    task: Arc<dyn TaskDefinitionRef>,
    input: JsonValue,
    options: TaskOptions,
  ) -> TxFuture<TaskId> {
    let tx = self.clone();
    self.write(async move {
      let mut owner: Option<AnyTaskRecord> = None;
      if let TaskOwnership::Task { task_id } = options.ownership {
        owner = tx.current_task(task_id).await?;
        tx.assert_open()?;
        let Some(owner) = &owner else {
          return Err(SessionError::error(format!(
            "Task owner {task_id} does not exist"
          )));
        };
        if options.background == Some(true) {
          return Err(SessionError::type_error(
            "A child task cannot be background",
          ));
        }
        if options
          .conversation_id
          .is_some_and(|id| id != owner.conversation_id)
        {
          return Err(SessionError::error(format!(
            "A child task lives in its owner's conversation {}",
            owner.conversation_id
          )));
        }
      }
      let conversation_id = owner
        .as_ref()
        .map(|owner| owner.conversation_id)
        .or(options.conversation_id)
        .or(tx.inner.scope.conversation_id);
      let Some(conversation_id) = conversation_id else {
        return Err(SessionError::type_error(
          "Tx.createTask() requires options.conversationId",
        ));
      };
      tx.require_conversation_open(conversation_id).await?;
      let checkpoint = task.initial(&input)?;
      let id: TaskId = tx.mint_open().await?;
      let record = AnyTaskRecord {
        id,
        conversation_id,
        kind: task.name().to_owned(),
        version: task.version(),
        input,
        owner: owner.as_ref().map(|owner| owner.id),
        background: options.background.unwrap_or(false),
        abort_requested: false,
        abort_reason: None,
        abandon_on_restart: options.abandon_on_restart == Some(true),
        state: TaskState::Pending { checkpoint },
        memos: None,
        started_at: None,
        ended_at: None,
      };
      tx.lock().task_entry(id).write = Some((TaskWriteKind::Create, record));
      Ok(id)
    })
  }

  #[must_use]
  pub fn create_submission(&self, create: SubmissionCreate) -> TxFuture<SubmissionRecord> {
    let tx = self.clone();
    self.write(async move {
      tx.require_conversation_open(create.conversation_id).await?;
      let id: SubmissionId = tx.mint_open().await?;
      let record = SubmissionRecord::from_create(create, id);
      tx.lock().submissions.push((id, record.clone()));
      Ok(record)
    })
  }

  /// # Errors
  pub fn settle_submission(
    &self,
    id: SubmissionId,
    settlement: SubmissionSettlement,
  ) -> SessionResult<()> {
    self.stage_submission_change(id, SubmissionChange::Settle(settlement))
  }

  /// # Errors
  pub fn place_submission(&self, id: SubmissionId, entry: EntryId) -> SessionResult<()> {
    self.stage_submission_change(id, SubmissionChange::Placed(entry))
  }

  fn stage_submission_change(
    &self,
    id: SubmissionId,
    change: SubmissionChange,
  ) -> SessionResult<()> {
    self.table_write()?.submission_changes.push((id, change));
    Ok(())
  }

  /// # Errors
  pub fn set_task(&self, value: AnyTaskRecord) -> SessionResult<()> {
    let mut state = self.table_write()?;
    let task = state.task_entry(value.id);
    let candidate = task.write.as_ref().map(|(_, record)| record);
    let problem = candidate.and_then(|candidate| {
      (candidate.state.status() == TaskStatus::Terminal)
        .then_some("already has a terminal candidate")
        .or_else(|| {
          (candidate.conversation_id != value.conversation_id)
            .then_some("cannot change conversations")
        })
    });
    if let Some(problem) = problem {
      return Err(SessionError::error(format!("Task {} {problem}", value.id)));
    }
    let kind = task
      .write
      .as_ref()
      .map_or(TaskWriteKind::Replace, |(kind, _)| *kind);
    let value = stamp_times(value, candidate, || self.inner.host.now());
    task.write = Some((kind, value));
    Ok(())
  }

  #[must_use]
  pub fn staged_tasks(&self) -> Vec<AnyTaskRecord> {
    self
      .lock()
      .tasks
      .values()
      .filter_map(|task| task.write.as_ref().map(|(_, record)| record.clone()))
      .collect()
  }

  #[must_use]
  pub fn staged_conversations(&self) -> Vec<ConversationRecord> {
    self
      .lock()
      .writes
      .iter()
      .filter_map(|write| {
        if let StorageWrite::Conversation { value } = write {
          Some(*value)
        } else {
          None
        }
      })
      .collect()
  }

  #[must_use]
  pub fn doc<D: SingletonDocToken>(&self, token: &D, locator: D::Locator<'_>) -> TxFuture<Draft> {
    let resolved = resolve_token_address(token, locator);
    self.doc_at(&erase(token), resolved, None)
  }

  #[must_use]
  pub fn doc_member<D: FamilyDocToken>(
    &self,
    token: &D,
    locator: D::Locator<'_>,
    seed: &D::Seed,
  ) -> TxFuture<Draft> {
    let resolved = resolve_token_address(token, locator);
    token
      .encode_seed(seed)
      .map_err(SessionError::from)
      .map_or_else(rejected, |seed| self.doc_at(&erase(token), resolved, seed))
  }

  #[must_use]
  pub fn retire_doc<D: DocToken>(&self, token: &D, locator: D::Locator<'_>) -> TxFuture<()> {
    let resolved = resolve_token_address(token, locator);
    self.retire_doc_at(&erase(token), resolved)
  }

  pub(crate) fn doc_at(
    &self,
    definition: &Definition,
    resolved: ResolvedAddress,
    seed: Option<JsonValue>,
  ) -> TxFuture<Draft> {
    let mut state = self.lock();
    if let Err(error) = state.assert_open() {
      return rejected(error);
    }
    if let DocumentScope::Task { task_id } = resolved.address.scope {
      if state
        .tasks
        .get(&task_id)
        .and_then(|task| task.write.as_ref())
        .is_some_and(|(_, record)| record.state.status() == TaskStatus::Terminal)
      {
        return rejected(SessionError::error(format!("Task {task_id} is terminal")));
      }
    }
    let latest = state.latest_document_by_address.get(&resolved.id).copied();
    let skip_load = latest.is_some_and(|index| state.documents[index].retire_on_commit);
    if let Some(index) = latest.filter(|index| !state.documents[*index].retire_on_commit) {
      let entry = &state.documents[index];
      if let Some(draft) = &entry.draft {
        return draft.clone().boxed();
      }
      if let Some(DocumentTarget::ForkCopy { record, source }) = entry.target.clone() {
        let tx = self.clone();
        let definition = definition.clone();
        let draft = self
          .track(async move {
            tx.acquire_fork_copy(index, definition, record, source)
              .await
          })
          .shared();
        state.documents[index].draft = Some(draft.clone());
        return draft.boxed();
      }
    }
    let seed = definition.is_family().then_some(seed).flatten();
    let index = state.stage_document(DocumentEntry::pending(resolved, definition));
    let tx = self.clone();
    let draft = self
      .track(async move { tx.acquire(index, seed, skip_load).await })
      .shared();
    state.documents[index].draft = Some(draft.clone());
    draft.boxed()
  }

  pub(crate) fn retire_doc_at(
    &self,
    definition: &Definition,
    resolved: ResolvedAddress,
  ) -> TxFuture<()> {
    let mut state = self.lock();
    if let Err(error) = state.assert_open() {
      return rejected(error);
    }
    if let Some(index) = state.latest_document_by_address.get(&resolved.id).copied() {
      let entry = &mut state.documents[index];
      if entry.retire_on_commit {
        return futures::future::ready(Ok(())).boxed();
      }
      if let Some(DocumentTarget::ForkCopy { record, .. }) = &entry.target {
        if let Err(error) = check_record_scope(definition.as_ref(), record) {
          return rejected(error.into());
        }
        entry.retire_on_commit = true;
        return futures::future::ready(Ok(())).boxed();
      }
      if let Some(draft) = entry.draft.clone() {
        entry.retire_on_commit = true;
        drop(state);
        return self.track(async move { draft.await.map(|_| ()) });
      }
    }
    let mut entry = DocumentEntry::pending(resolved, definition);
    entry.retire_on_commit = true;
    let index = state.stage_document(entry);
    drop(state);
    let tx = self.clone();
    self.track(async move { tx.find_retirement(index).await })
  }

  fn entry_parts(&self, index: usize) -> (Definition, String, DocumentAddress) {
    let state = self.lock();
    let entry = &state.documents[index];
    (
      entry
        .definition
        .clone()
        .expect("acquired entries carry their definition"),
      entry.address_id.clone(),
      entry.address.clone(),
    )
  }

  async fn acquire(
    &self,
    index: usize,
    seed: Option<JsonValue>,
    skip_load: bool,
  ) -> SessionResult<Draft> {
    let (definition, address_id, address) = self.entry_parts(index);
    let loaded = if skip_load {
      None
    } else {
      self
        .inner
        .host
        .load(
          definition.clone(),
          address_id,
          address.clone(),
          self.context().clone(),
        )
        .await?
    };
    if let Some(loaded) = loaded {
      let mut state = self.lock_open()?;
      loaded.check_definition(&definition)?;
      let change = loaded.tracker.begin_change();
      return state.documents[index].begin(DocumentTarget::Loaded(loaded), change);
    }
    self.assert_open()?;
    match address.scope {
      DocumentScope::Session => {}
      DocumentScope::Conversation { conversation_id } => {
        self.require_conversation(conversation_id).await?;
      }
      DocumentScope::Task { task_id } => {
        let task = self.current_task(task_id).await?;
        let Some(task) = task else {
          return Err(SessionError::error(format!(
            "Task {task_id} does not exist"
          )));
        };
        if task.state.status() == TaskStatus::Terminal {
          return Err(SessionError::error(format!("Task {task_id} is terminal")));
        }
      }
    }
    self.assert_open()?;
    let value = definition.initial(seed.as_ref())?;
    let id: DocumentId = self.mint_open().await?;
    let mut state = self.lock_open()?;
    let record = document_create(definition.as_ref(), &address, id)?;
    let tracker = track(JsonValue::Object(value))?;
    let change = tracker.begin_change();
    state.documents[index].begin(
      DocumentTarget::Created {
        record,
        version: definition.version(),
        tracker,
      },
      change,
    )
  }

  async fn acquire_fork_copy(
    &self,
    index: usize,
    definition: Definition,
    record: DocumentCreate,
    source: DocumentCopySource,
  ) -> SessionResult<Draft> {
    let stored = self
      .storage()
      .document(source.id, source.at, self.context())
      .await?;
    self.assert_open()?;
    let stored = checked_copy_source(source.id, stored, &record).map_err(SessionError::error)?;
    let value =
      materialize_document_value(definition.as_ref(), &record, stored.version, &stored.value)?;
    let tracker = track(JsonValue::Object(value))?;
    let mut state = self.lock_open()?;
    let change = tracker.begin_change();
    let version = definition.version();
    let entry = &mut state.documents[index];
    entry.definition = Some(definition);
    entry.begin(
      DocumentTarget::Created {
        record,
        version,
        tracker,
      },
      change,
    )
  }

  async fn find_retirement(&self, index: usize) -> SessionResult<()> {
    let (definition, address_id, address) = self.entry_parts(index);
    let cached = self
      .inner
      .host
      .cached(&address_id)
      .map(|loaded| loaded.record.clone());
    let record = if let Some(record) = cached {
      Some(record)
    } else {
      self
        .storage()
        .find_document(&address, DocumentPoint::Current, self.context())
        .await?
    };
    let mut state = self.lock_open()?;
    let Some(record) = record else {
      return Ok(());
    };
    check_record_scope(definition.as_ref(), &record)?;
    state.documents[index].target = Some(DocumentTarget::RetireOnly(record));
    Ok(())
  }

  pub(crate) async fn settle_failure(&self) {
    {
      let mut state = self.lock();
      state.sealed = true;
      state.abort_changes();
    }
    self.drain_pending().await;
  }

  pub(crate) async fn settle_success(&self) -> SessionResult<Vec<StorageWrite>> {
    let pending = {
      let mut state = self.lock();
      state.sealed = true;
      *self.inner.pending.borrow() > 0
    };
    if pending {
      self.lock().abort_changes();
      self.drain_pending().await;
      return Err(SessionError::error(
        "Session commit callback settled before its pending Tx operations",
      ));
    }
    let result = self.prepare_and_assemble().await;
    result.inspect_err(|_| {
      self.lock().abort_changes();
    })
  }

  async fn prepare_and_assemble(&self) -> SessionResult<Vec<StorageWrite>> {
    {
      let mut state = self.lock();
      for document in &mut state.documents {
        let Some(change) = &document.change else {
          continue;
        };
        document.prepared = Some(change.prepare()?);
      }
    }
    self.assemble().await
  }

  pub(crate) fn discard(&self) {
    self.lock().abort_changes();
  }

  pub(crate) fn adopt(&self, seq: Seq) -> SessionResult<Vec<DocumentCommitChange>> {
    let state = self.lock();
    let mut publications = Vec::new();
    for plan in &state.plans {
      let (committed, mut record) = match &plan.record {
        PlanRecord::Committed(record) => (true, record.clone()),
        PlanRecord::New(record) => (false, DocumentRecord::from_create(record.clone(), seq)),
      };
      if plan.retire {
        record.retired_at = Some(seq);
      }
      if let Some(change) = &plan.change {
        let adopt = change
          .loaded
          .as_ref()
          .map_or(!plan.retire, |_| !change.ops.is_empty());
        if adopt {
          change.tracker.adopt(&change.prepared)?;
        } else {
          change.prepared.abort();
        }
        if let Some(loaded) = &change.loaded {
          loaded
            .stored_version
            .fetch_max(change.version, Ordering::Relaxed);
          if adopt && !plan.retire {
            self.inner.host.touch(&plan.address_id);
          }
          if let Some(StorageWrite::DocumentChange { content, .. }) = &plan.content {
            if matches!(content, DocumentContent::Base(_)) {
              loaded.deltas_since_base.store(0, Ordering::Relaxed);
            } else {
              loaded.deltas_since_base.fetch_add(1, Ordering::Relaxed);
            }
          }
        } else if !plan.retire {
          self.inner.host.install(LoadedDocument::new(
            plan.address_id.clone(),
            record.clone(),
            change.version,
            change.version,
            0,
            change.tracker.clone(),
          ));
        }
      }
      let conversation_id = plan.conversation_id;
      if plan.retire {
        if committed {
          self.inner.host.evict(&plan.address_id, record.id);
        }
        publications.push(DocumentCommitChange::Document {
          record,
          conversation_id,
          version: None,
          value: None,
          ops: empty_operations(),
        });
      } else if let (
        Some(StorageWrite::DocumentCopy { source, .. }),
        DocumentRecordScope::Conversation {
          conversation_id, ..
        },
      ) = (&plan.content, record.scope)
      {
        publications.push(DocumentCommitChange::Copy {
          record,
          conversation_id,
          source: *source,
        });
      } else if let Some(change) = plan.change.as_ref().filter(|_| publishes(plan)) {
        let ops = change
          .loaded
          .as_ref()
          .map_or_else(empty_operations, |_| Arc::clone(&change.ops));
        publications.push(DocumentCommitChange::Document {
          record,
          conversation_id,
          version: Some(change.version),
          value: Some(object_value(change.prepared.value())),
          ops,
        });
      }
    }
    Ok(publications)
  }

  async fn assemble(&self) -> SessionResult<Vec<StorageWrite>> {
    let mut plans = {
      let state = self.lock();
      state
        .documents
        .iter()
        .filter_map(plan_document)
        .collect::<Vec<_>>()
    };
    self.reject_fork_source_writes(&plans)?;
    self.validate_owners().await?;
    let replaced: Vec<(TaskId, ConversationId)> = self
      .lock()
      .tasks
      .iter()
      .filter_map(|(id, task)| {
        let (TaskWriteKind::Replace, record) = task.write.as_ref()? else {
          return None;
        };
        Some((*id, record.conversation_id))
      })
      .collect();
    for (id, conversation_id) in replaced {
      let Some(committed) = self.committed_task(id).await? else {
        return Err(SessionError::error(format!("Task {id} does not exist")));
      };
      if committed.state.status() == TaskStatus::Terminal {
        return Err(SessionError::error(format!(
          "Task {id} is already terminal"
        )));
      }
      if committed.conversation_id != conversation_id {
        return Err(SessionError::error(format!(
          "Task {id} cannot change conversations"
        )));
      }
    }

    self.retire_terminal_task_documents(&mut plans).await?;
    self.resolve_publication_conversations(&mut plans).await?;
    let submissions = self.resolve_submission_changes().await?;

    let mut state = self.lock();
    let mut writes = std::mem::take(&mut state.writes);
    writes.extend(
      submissions
        .into_iter()
        .map(|(_, value)| StorageWrite::Submission { value }),
    );
    writes.extend(state.tasks.values().filter_map(|task| {
      task.write.as_ref().map(|(_, record)| StorageWrite::Task {
        value: record.clone(),
      })
    }));
    for plan in &mut plans {
      if let (
        Some(StorageWrite::DocumentChange {
          id,
          content: DocumentContent::Delta(_),
        }),
        Some(change),
      ) = (&plan.content, &plan.change)
      {
        let checkpoint = change.loaded.as_ref().and_then(|loaded| {
          let info = CheckpointInfo {
            deltas_since_base: loaded.deltas_since_base(),
          };
          let value = object_value(change.prepared.value());
          let checkpoint = change
            .definition
            .as_ref()
            .is_some_and(|definition| definition.checkpoint_when(&value, &change.ops, info));
          checkpoint.then_some(value)
        });
        if let Some(value) = checkpoint {
          plan.content = Some(StorageWrite::DocumentChange {
            id: *id,
            content: DocumentContent::Base(DocumentBase {
              version: change.version,
              value,
            }),
          });
        }
      }
      writes.extend(plan.content.iter().cloned());
      writes.extend(plan.retire.then_some(StorageWrite::DocumentRetire {
        id: plan.record.id(),
      }));
    }
    state.plans = plans;
    Ok(writes)
  }

  async fn retire_terminal_task_documents(
    &self,
    plans: &mut Vec<DocumentPlan>,
  ) -> SessionResult<()> {
    let storage = self.storage();
    let terminal_tasks: Vec<(TaskId, TaskWriteKind)> = self
      .lock()
      .tasks
      .values()
      .filter_map(|task| {
        task.write.as_ref().and_then(|(kind, record)| {
          (record.state.status() == TaskStatus::Terminal).then_some((record.id, *kind))
        })
      })
      .collect();
    if !terminal_tasks.is_empty() {
      let mut retiring = HashSet::new();
      for plan in plans.iter_mut().filter(|plan| {
        let DocumentRecordScope::Task { task_id } = plan.record.scope() else {
          return false;
        };
        terminal_tasks.iter().any(|(id, _)| *id == task_id)
      }) {
        plan.retire = true;
        retiring.insert(plan.record.id());
      }
      for task_id in terminal_tasks
        .iter()
        .filter_map(|(task_id, kind)| (*kind != TaskWriteKind::Create).then_some(*task_id))
      {
        let mut cursor: Option<Cursor> = None;
        loop {
          let query = DocumentQuery {
            scope: DocumentScope::Task { task_id },
            at: DocumentPoint::Current,
            kind: None,
          };
          let page = storage
            .scan_documents(
              &query,
              INTERNAL_SCAN_PAGE_SIZE,
              cursor.as_ref(),
              self.context(),
            )
            .await?;
          for record in page
            .items
            .into_iter()
            .filter(|record| retiring.insert(record.id()))
          {
            plans.push(DocumentPlan {
              address_id: address_id(&record_address(&record)),
              record: PlanRecord::Committed(record),
              retire: true,
              content: None,
              change: None,
              conversation_id: None,
            });
          }
          let Some(next) = page.next else {
            break;
          };
          cursor = Some(next);
        }
      }
    }

    Ok(())
  }

  async fn resolve_publication_conversations(
    &self,
    plans: &mut [DocumentPlan],
  ) -> SessionResult<()> {
    for plan in plans.iter_mut().filter(|plan| publishes(plan)) {
      match plan.record.scope() {
        DocumentRecordScope::Session => {}
        DocumentRecordScope::Conversation {
          conversation_id, ..
        } => {
          plan.conversation_id = Some(conversation_id);
        }
        DocumentRecordScope::Task { task_id } => {
          let known = self.lock().task_entry(task_id).publication_conversation_id;
          let resolved = if known.is_some() {
            known
          } else {
            let current = self.current_task(task_id).await?;
            let resolved = current.map(|task| task.conversation_id);
            self.lock().task_entry(task_id).publication_conversation_id = resolved;
            resolved
          };
          plan.conversation_id = resolved;
        }
      }
    }

    Ok(())
  }

  async fn resolve_submission_changes(
    &self,
  ) -> SessionResult<Vec<(SubmissionId, SubmissionRecord)>> {
    let storage = self.storage();
    let (mut submissions, changes) = {
      let mut state = self.lock();
      (
        std::mem::take(&mut state.submissions),
        std::mem::take(&mut state.submission_changes),
      )
    };
    for (id, change) in &changes {
      let staged = submissions
        .iter_mut()
        .find(|(submission_id, _)| submission_id == id);
      let committed;
      let current = if let Some((_, record)) = &staged {
        record
      } else {
        let Some(record) = storage.submission(*id, self.context()).await? else {
          return Err(SessionError::error(format!(
            "Submission {id} does not exist"
          )));
        };
        committed = record;
        &committed
      };
      let Some(next) = apply_submission_change(current, change)? else {
        continue;
      };
      if let Some((_, record)) = staged {
        *record = next;
      } else {
        submissions.push((*id, next));
      }
    }

    Ok(submissions)
  }

  async fn validate_owners(&self) -> SessionResult<()> {
    let owners: Vec<(&'static str, TaskId)> = {
      let state = self.lock();
      state
        .writes
        .iter()
        .filter_map(|write| {
          let StorageWrite::Conversation {
            value: ConversationRecord {
              owner: Some(owner), ..
            },
          } = write
          else {
            return None;
          };
          Some(("Conversation owner task", owner.task_id))
        })
        .chain(state.tasks.values().filter_map(|task| {
          let Some((TaskWriteKind::Create, record)) = &task.write else {
            return None;
          };
          let owner = record.owner?;
          Some(("Task owner", owner))
        }))
        .collect()
    };
    for (what, task_id) in owners {
      let Some(task) = self.current_task(task_id).await? else {
        return Err(SessionError::error(format!(
          "{what} {task_id} does not exist"
        )));
      };
      let status = task.state.status();
      let problem = matches!(status, TaskStatus::Terminal)
        .then_some("terminal")
        .or_else(|| matches!(status, TaskStatus::Completing).then_some("completing"))
        .or_else(|| task.abort_requested.then_some("abort-marked"));
      if let Some(problem) = problem {
        return Err(SessionError::error(format!(
          "{what} {task_id} is {problem}"
        )));
      }
    }
    Ok(())
  }

  fn reject_fork_source_writes(&self, plans: &[DocumentPlan]) -> SessionResult<()> {
    let state = self.lock();
    for plan in plans {
      if plan.content.is_none() && !plan.retire {
        continue;
      }
      let id = plan.record.id();
      if state.fork_source_document_ids.contains(&id) {
        return Err(SessionError::error(format!(
          "Cannot change fork source document {id} in the fork transaction"
        )));
      }
      let DocumentRecordScope::Conversation {
        conversation_id,
        semantics,
      } = plan.record.scope()
      else {
        continue;
      };
      let known = state
        .fork_source_conversation_ids
        .contains(&conversation_id);
      if known && semantics.fork() == DocumentFork::Current {
        return Err(SessionError::error(format!(
          "Cannot fork conversation {conversation_id} while changing its current-policy documents"
        )));
      }
    }
    Ok(())
  }

  async fn require_conversation(&self, id: ConversationId) -> SessionResult<()> {
    if self.lock().created_conversation_ids.contains(&id) {
      return Ok(());
    }
    let Some(_) = self.storage().conversation(id, self.context()).await? else {
      return Err(SessionError::error(format!(
        "Conversation {id} does not exist"
      )));
    };
    Ok(())
  }

  async fn require_conversation_open(&self, id: ConversationId) -> SessionResult<()> {
    self
      .require_conversation(id)
      .await
      .and_then(|()| self.assert_open())
  }

  async fn current_task(&self, id: TaskId) -> SessionResult<Option<AnyTaskRecord>> {
    let candidate = self
      .lock()
      .tasks
      .get(&id)
      .and_then(|task| task.write.as_ref())
      .map(|(_, record)| record.clone());
    if let Some(record) = candidate {
      Ok(Some(record))
    } else {
      self.committed_task(id).await
    }
  }

  fn committed_task(&self, id: TaskId) -> TaskRead {
    let mut state = self.lock();
    let task = state.task_entry(id);
    task
      .committed_read
      .get_or_insert_with(|| {
        let (storage, cx) = (self.storage(), self.context().clone());
        async move { storage.task(id, &cx).await.map_err(SessionError::from) }
          .boxed()
          .shared()
      })
      .clone()
  }
}

pub(crate) fn erase<D: DocToken>(token: &D) -> Definition {
  Arc::new(*token)
}

pub(crate) async fn join<T>(handle: tokio::task::JoinHandle<SessionResult<T>>) -> SessionResult<T> {
  handle.await.unwrap_or_else(|error| {
    error.try_into_panic().map_or_else(
      |_| {
        Err(SessionError::error(
          "Session operation was cancelled by runtime shutdown",
        ))
      },
      |panic| std::panic::resume_unwind(panic),
    )
  })
}

fn stamp_times(
  mut value: AnyTaskRecord,
  candidate: Option<&AnyTaskRecord>,
  now: impl Fn() -> f64,
) -> AnyTaskRecord {
  let status = value.state.status();
  let started_at = candidate
    .and_then(|candidate| candidate.started_at)
    .or(value.started_at)
    .or_else(|| (status == TaskStatus::Running).then(&now));
  let ended_at = candidate
    .and_then(|candidate| candidate.ended_at)
    .or(value.ended_at)
    .or_else(|| (status == TaskStatus::Terminal).then(&now));
  value.started_at = started_at;
  value.ended_at = ended_at;
  value
}
