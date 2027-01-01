#[path = "replay.rs"]
mod replay;

pub(super) use replay::{SnapshotEntries, Target};

use std::collections::HashSet;
use std::error::Error;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use super::plan::{Act, Plan};
use crate::env::{CreateDirOptions, FileError, FileSystem, RemoveOptions};
use crate::errors::StorageError;
use crate::storage::scan::safe_integer;
use crate::storage::{MemoryStorage, PreparedMemoryCommit};
use crate::tree::TreeHistory;
use crate::types::{
  AnyTaskRecord, ConversationId, ConversationQuery, ConversationRecord, Cursor, DocumentAddress,
  DocumentId, DocumentPoint, DocumentQuery, DocumentRecord, EntryId, EntryQuery, EntryRecord, Page,
  Seq, Storage, StorageWrite, StoredDocument, StoredEntry, SubmissionId, SubmissionQuery,
  SubmissionRecord, TaskId, TaskQuery,
};
use eukhe_chord::context::Context;
use eukhe_chord::json::{to_json, write_json, JsonObject, JsonValue};
use futures::future::{try_join_all, BoxFuture};
use futures::lock::Mutex as AsyncMutex;
use indexmap::{IndexMap, IndexSet};

const FORMAT_VERSION: f64 = 1.0;
pub(super) const MAIN_FILE: &str = "main.jsonl";
const RECLAIM_SUFFIX: &str = ".reclaim";
const JSONL_SUFFIX: &str = ".jsonl";
const TASK_FILE_PREFIX: &str = "task-";
const DOC_FILE_PREFIX: &str = "doc-";

const REMOVE_FILE: RemoveOptions = RemoveOptions {
  recursive: false,
  force: true,
};

type Cause = Arc<dyn Error + Send + Sync + 'static>;
pub(super) type Check<'a> = Box<
  dyn FnOnce(Box<dyn crate::types::DocumentReader>) -> BoxFuture<'a, Result<(), StorageError>>
    + Send
    + 'a,
>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JsonlStorageOptions {
  pub fsync: bool,
  pub history: CommitHistory,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommitHistory {
  #[default]
  Drop,
  Keep,
  StateTree,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryCommit {
  pub seq: Seq,
  pub writes: Vec<StorageWrite>,
}

#[derive(Clone, Debug, thiserror::Error)]
#[error("{message}")]
pub struct JsonlCorruptionError {
  message: String,
  #[source]
  cause: Option<Cause>,
}

impl JsonlCorruptionError {
  pub const NAME: &'static str = "JsonlCorruptionError";

  fn new(message: impl Into<String>) -> Self {
    Self {
      message: message.into(),
      cause: None,
    }
  }

  fn caused(message: impl Into<String>, cause: Cause) -> Self {
    Self {
      message: message.into(),
      cause: Some(cause),
    }
  }

  #[must_use]
  pub fn message(&self) -> &str {
    &self.message
  }

  #[must_use]
  pub fn cause(&self) -> Option<&Cause> {
    self.cause.as_ref()
  }
}

#[derive(Clone, Debug, thiserror::Error)]
#[error("JSONL storage is poisoned and must be reopened")]
pub struct JsonlStoragePoisonedError {
  #[source]
  cause: Cause,
}

impl JsonlStoragePoisonedError {
  pub const NAME: &'static str = "JsonlStoragePoisonedError";

  #[must_use]
  pub fn cause(&self) -> &Cause {
    &self.cause
  }
}

#[derive(Clone, Debug, thiserror::Error)]
#[error("JSONL {action} failed: {}", .cause.message)]
pub struct JsonlFileError {
  action: String,
  #[source]
  cause: FileError,
}

impl JsonlFileError {
  #[must_use]
  pub fn cause(&self) -> &FileError {
    &self.cause
  }
}

#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("JSONL commit was cancelled during publication")]
pub struct JsonlCommitCancelledError;

#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("JsonlStorage is closed")]
struct ClosedError;

#[derive(Clone, Debug, thiserror::Error)]
#[error("JSONL plan: {0}")]
struct JsonlPlanError(String);

struct Publish<'a> {
  encoded: &'a EncodedCommit,
  paths: &'a [String],
}

impl Publish<'_> {
  fn sidecar(&self, step: Act, index: usize) -> Result<(&str, &str, &str), Cause> {
    let (Some((file, content)), Some(path)) = (
      self.encoded.sidecars.get_index(index),
      self.paths.get(index),
    ) else {
      return Err(plan_cause(JsonlPlanError(format!(
        "{step:?} names no sidecar file of the commit"
      ))));
    };
    Ok((file, content, path))
  }
}

fn require_publish<'a, 'b>(
  commit: Option<&'a Publish<'b>>,
  step: Act,
) -> Result<&'a Publish<'b>, Cause> {
  commit.ok_or_else(|| {
    plan_cause(JsonlPlanError(format!(
      "{step:?} acts on a commit outside one"
    )))
  })
}

fn error_from_file(action: impl Into<String>, error: FileError) -> JsonlFileError {
  JsonlFileError {
    action: action.into(),
    cause: error,
  }
}

fn file_cause(action: impl Into<String>, error: FileError) -> Cause {
  Arc::new(error_from_file(action, error))
}

fn plan_cause(error: JsonlPlanError) -> Cause {
  Arc::new(error)
}

fn failed(error: impl Error + Send + Sync + 'static) -> StorageError {
  StorageError::failed(error)
}

fn corruption(message: impl Into<String>) -> StorageError {
  failed(JsonlCorruptionError::new(message))
}

fn get<'a>(value: &'a JsonValue, key: &str) -> Option<&'a JsonValue> {
  value.as_object().and_then(|object| object.get(key))
}

fn is_object(value: Option<&JsonValue>) -> bool {
  value.is_some_and(JsonValue::is_object)
}

fn type_of(value: &JsonValue) -> Option<&str> {
  get(value, "type").and_then(JsonValue::as_str)
}

fn content_kind(content: &JsonValue) -> Option<&str> {
  get(content, "kind").and_then(JsonValue::as_str)
}

fn is_base_content(content: &JsonValue) -> bool {
  content_kind(content) == Some("base")
}

fn status_of(task: &JsonValue) -> Option<&str> {
  get(task, "state")
    .and_then(|state| get(state, "status"))
    .and_then(JsonValue::as_str)
}

fn is_terminal(task: &JsonValue) -> bool {
  status_of(task) == Some("terminal")
}

pub(super) fn is_sidecar_file_name(name: &str) -> bool {
  name.strip_suffix(JSONL_SUFFIX).is_some_and(is_sidecar_stem)
}

fn is_reclaim_file_name(name: &str) -> bool {
  name
    .strip_suffix(RECLAIM_SUFFIX)
    .is_some_and(is_sidecar_file_name)
}

fn is_sidecar_stem(stem: &str) -> bool {
  let Some(digits) = stem
    .strip_prefix(DOC_FILE_PREFIX)
    .or_else(|| stem.strip_prefix(TASK_FILE_PREFIX))
  else {
    return false;
  };
  digits == "0"
    || (!digits.is_empty()
      && !digits.starts_with('0')
      && digits.bytes().all(|byte| byte.is_ascii_digit()))
}

fn is_current_only(record: &JsonValue) -> bool {
  let scope_kind = get(record, "scope")
    .and_then(|scope| get(scope, "kind"))
    .and_then(JsonValue::as_str);
  let history = get(record, "history").and_then(JsonValue::as_str);
  scope_kind != Some("conversation") || history == Some("latest")
}

fn append_json_line(out: &mut String, value: &JsonValue) {
  write_json(out, value);
  out.push('\n');
}

fn object<const N: usize>(entries: [(&str, JsonValue); N]) -> JsonValue {
  JsonValue::Object(Arc::new(entries.into_iter().collect::<JsonObject>()))
}

fn number(value: i64) -> JsonValue {
  JsonValue::try_from(value).unwrap_or(JsonValue::Null)
}

#[derive(Clone, Debug)]
enum MainOperation {
  Record(JsonValue),
  Task {
    id: i64,
    write: JsonValue,
  },
  TaskSidecar {
    id: i64,
    ordinal: i64,
  },
  Document {
    record: Option<JsonValue>,
    id: i64,
    ordinal: i64,
  },
  DocumentRetire {
    id: i64,
    write: JsonValue,
  },
}

#[derive(Clone, Debug)]
struct MainMarker {
  seq: i64,
  writes: Vec<MainOperation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Sidecar {
  Task(i64),
  Document(i64),
}

impl Sidecar {
  fn file_name(self) -> String {
    let (prefix, id) = match self {
      Self::Task(id) => (TASK_FILE_PREFIX, id),
      Self::Document(id) => (DOC_FILE_PREFIX, id),
    };
    format!("{prefix}{id}{JSONL_SUFFIX}")
  }

  fn from_file(file: &str) -> Option<Self> {
    let id = file_numeric_id(file)?;
    Some(if file.starts_with(TASK_FILE_PREFIX) {
      Self::Task(id)
    } else {
      Self::Document(id)
    })
  }
}

#[derive(Clone, Debug)]
struct SidecarRecord {
  seq: i64,
  ordinal: i64,
  sidecar: Sidecar,
  value: JsonValue,
}

impl SidecarRecord {
  fn position(&self) -> (i64, i64) {
    (self.seq, self.ordinal)
  }
}

#[derive(Clone, Debug)]
struct EncodedCommit {
  marker: String,
  sidecars: IndexMap<String, String>,
}

#[derive(Default)]
struct SidecarChanges {
  current_only: HashSet<i64>,
  retired: IndexSet<i64>,
  bases: IndexSet<i64>,
  final_tasks: IndexMap<i64, bool>,
}

impl SidecarChanges {
  fn document_marker(
    &mut self,
    write: &JsonValue,
    content: JsonValue,
    add_sidecar: impl FnOnce(String, JsonValue) -> Result<i64, StorageError>,
  ) -> Result<JsonValue, StorageError> {
    let record = get(write, "record");
    let id = &record.unwrap_or(write)["id"];
    let numeric = safe_integer(Some(id));
    let field = if let Some(record) = record {
      if let Some(id) = numeric.filter(|_| is_current_only(record)) {
        self.current_only.insert(id);
      }
      ("record", record.clone())
    } else {
      if let Some(id) = numeric.filter(|_| is_base_content(&content)) {
        self.bases.insert(id);
      }
      ("id", id.clone())
    };
    let ordinal = add_sidecar(
      Sidecar::Document(numeric.unwrap_or(0)).file_name(),
      object([
        ("type", "document".into()),
        ("id", id.clone()),
        ("content", content),
      ]),
    )?;
    Ok(object([
      ("type", write["type"].clone()),
      field,
      ("ordinal", number(ordinal)),
    ]))
  }

  fn adopt(self, state: &mut State) {
    state.current_only_documents.extend(self.current_only);
    for (id, terminal) in self.final_tasks {
      if terminal {
        state.live_task_sidecars.remove(&id);
      } else {
        state.live_task_sidecars.insert(id);
      }
    }
  }
}

fn parse_json(text: &str, description: &str) -> Result<JsonValue, StorageError> {
  JsonValue::parse(text).map_err(|error| {
    failed(JsonlCorruptionError::caused(
      format!("Malformed complete {description}"),
      Arc::new(error),
    ))
  })
}

fn sequence(value: &JsonValue, kind: &str) -> Option<i64> {
  safe_integer(get(value, "seq")).filter(|seq| {
    *seq >= 1
      && type_of(value) == Some(kind)
      && get(value, "format").and_then(JsonValue::as_f64) == Some(FORMAT_VERSION)
  })
}

fn ordinal(value: &JsonValue) -> Option<i64> {
  safe_integer(get(value, "ordinal")).filter(|ordinal| *ordinal >= 0)
}

fn with_id(value: Option<&JsonValue>) -> Option<(&JsonValue, i64)> {
  let value = value?;
  safe_integer(get(value, "id")).map(|id| (value, id))
}

fn task_value(write: &JsonValue) -> Option<(&JsonValue, i64)> {
  with_id(get(write, "value")).filter(|(task, _)| is_object(get(task, "state")))
}

type MainOperationParser = fn(&JsonValue, &str, &str) -> Result<MainOperation, StorageError>;

fn invalid_write(description: &str, what: &str) -> StorageError {
  corruption(format!("Invalid {what} in {description}"))
}

fn parse_record_write(
  value: &JsonValue,
  kind: &str,
  description: &str,
) -> Result<MainOperation, StorageError> {
  with_id(get(value, "value"))
    .map(|_| MainOperation::Record(value.clone()))
    .ok_or_else(|| invalid_write(description, &format!("{kind} write")))
}

fn parse_task_write(
  value: &JsonValue,
  _kind: &str,
  description: &str,
) -> Result<MainOperation, StorageError> {
  task_value(value)
    .filter(|(task, _)| is_terminal(task))
    .map(|(_, id)| MainOperation::Task {
      id,
      write: value.clone(),
    })
    .ok_or_else(|| invalid_write(description, "terminal task write"))
}

fn parse_retire_write(
  value: &JsonValue,
  _kind: &str,
  description: &str,
) -> Result<MainOperation, StorageError> {
  safe_integer(get(value, "id"))
    .map(|id| MainOperation::DocumentRetire {
      id,
      write: value.clone(),
    })
    .ok_or_else(|| invalid_write(description, "document retirement"))
}

fn parse_task_sidecar_write(
  value: &JsonValue,
  _kind: &str,
  description: &str,
) -> Result<MainOperation, StorageError> {
  safe_integer(get(value, "id"))
    .zip(ordinal(value))
    .map(|(id, ordinal)| MainOperation::TaskSidecar { id, ordinal })
    .ok_or_else(|| invalid_write(description, "task sidecar write"))
}

fn parse_document_create_write(
  value: &JsonValue,
  _kind: &str,
  description: &str,
) -> Result<MainOperation, StorageError> {
  with_id(get(value, "record"))
    .zip(ordinal(value))
    .map(|((record, id), ordinal)| MainOperation::Document {
      id,
      record: Some(record.clone()),
      ordinal,
    })
    .ok_or_else(|| invalid_write(description, "document creation"))
}

fn parse_document_change_write(
  value: &JsonValue,
  _kind: &str,
  description: &str,
) -> Result<MainOperation, StorageError> {
  safe_integer(get(value, "id"))
    .zip(ordinal(value))
    .map(|(id, ordinal)| MainOperation::Document {
      id,
      record: None,
      ordinal,
    })
    .ok_or_else(|| invalid_write(description, "document change"))
}

const MAIN_OPERATION_PARSERS: [(&str, MainOperationParser); 6] = [
  ("conversation", parse_record_write),
  ("entry", parse_record_write),
  ("submission", parse_record_write),
  ("task", parse_task_write),
  ("document.retire", parse_retire_write),
  ("task.sidecar", parse_task_sidecar_write),
];

const DOCUMENT_OPERATION_PARSERS: [(&str, MainOperationParser); 2] = [
  ("document.create", parse_document_create_write),
  ("document.change", parse_document_change_write),
];

fn validate_main_operation(
  value: &JsonValue,
  description: &str,
) -> Result<MainOperation, StorageError> {
  let Some(kind) = type_of(value) else {
    return Err(invalid_write(description, "write"));
  };
  let parser = MAIN_OPERATION_PARSERS
    .iter()
    .chain(&DOCUMENT_OPERATION_PARSERS)
    .find_map(|(name, parse)| (*name == kind).then_some(*parse))
    .ok_or_else(|| corruption(format!("Unknown write type in {description}")))?;
  parser(value, kind, description)
}

fn parse_main_marker(text: &str, line: usize) -> Result<MainMarker, StorageError> {
  let description = format!("{MAIN_FILE} line {line}");
  let value = parse_json(text, &description)?;
  let seq = sequence(&value, "commit");
  let writes = get(&value, "writes").and_then(JsonValue::as_array);
  let (Some(seq), Some(writes)) = (seq, writes) else {
    return Err(corruption(format!(
      "Invalid commit marker in {description}"
    )));
  };
  let writes = writes
    .iter()
    .map(|write| validate_main_operation(write, &description))
    .collect::<Result<Vec<_>, _>>()?;
  Ok(MainMarker { seq, writes })
}

fn document_content<'a>(
  value: Option<&'a JsonValue>,
  description: &str,
) -> Result<&'a JsonValue, StorageError> {
  let invalid = || corruption(format!("Invalid document content in {description}"));
  let content = value
    .filter(|content| safe_integer(get(content, "version")).is_some_and(|version| version >= 1))
    .ok_or_else(invalid)?;
  let kind = content_kind(content);
  if let Some("base") = kind.filter(|_| is_object(get(content, "value"))) {
    return Ok(content);
  }
  if let Some("delta") = kind.filter(|_| get(content, "ops").is_some_and(JsonValue::is_array)) {
    return Ok(content);
  }
  Err(invalid())
}

fn parse_sidecar_record(
  text: &str,
  file: &str,
  line: usize,
) -> Result<SidecarRecord, StorageError> {
  let description = format!("{file} line {line}");
  let value = parse_json(text, &description)?;
  let invalid = || corruption(format!("Invalid sidecar record in {description}"));
  let seq = sequence(&value, "record").ok_or_else(invalid)?;
  let ordinal = ordinal(&value).ok_or_else(invalid)?;
  let payload = get(&value, "payload");
  let Some((payload, payload_type)) =
    payload.and_then(|payload| type_of(payload).map(|kind| (payload, kind)))
  else {
    return Err(invalid());
  };
  let (sidecar, data) = if payload_type == "task" {
    let Some((task, id)) = task_value(payload).filter(|(task, _)| !is_terminal(task)) else {
      return Err(::core::convert::Into::into(corruption(format!(
        "Invalid live task record in {description}"
      ))));
    };
    (Sidecar::Task(id), task)
  } else if payload_type == "document" {
    let Some(id) = safe_integer(get(payload, "id")) else {
      return Err(::core::convert::Into::into(corruption(format!(
        "Invalid document record in {description}"
      ))));
    };
    let content = document_content(get(payload, "content"), &description)?;
    (Sidecar::Document(id), content)
  } else {
    return Err(corruption(format!(
      "Unknown sidecar record type in {description}"
    )));
  };
  Ok(SidecarRecord {
    value: data.clone(),
    seq,
    ordinal,
    sidecar,
  })
}

#[derive(Default)]
pub(super) enum Writer {
  #[default]
  External,
  Exclusive {
    _lease: Box<dyn Send + Sync>,
  },
  Closed,
}

#[derive(Default)]
struct State {
  writer: Writer,
  poison: Option<Arc<JsonlStoragePoisonedError>>,
  current_only_documents: HashSet<i64>,
  live_task_sidecars: HashSet<i64>,
  durable_entries: HashSet<String>,
  history: Option<Vec<HistoryCommit>>,
  tree_history: Option<TreeHistory>,
}

struct Publication<'a> {
  storage: &'a JsonlStorage,
  settled: bool,
}

impl Publication<'_> {
  fn settle(mut self) {
    self.settled = true;
  }
}

impl Drop for Publication<'_> {
  fn drop(&mut self) {
    if !self.settled {
      self.storage.poison(Arc::new(JsonlCommitCancelledError));
    }
  }
}

pub struct JsonlStorage {
  fs: Arc<dyn FileSystem>,
  directory: String,
  main_path: String,
  fsync: bool,
  memory: MemoryStorage,
  state: Mutex<State>,
  plan: Mutex<Plan>,
  commit_lock: AsyncMutex<()>,
}

impl std::fmt::Debug for JsonlStorage {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("JsonlStorage")
      .field("directory", &self.directory)
      .field("fsync", &self.fsync)
      .finish_non_exhaustive()
  }
}

impl JsonlStorage {
  /// # Errors
  pub async fn open(
    directory: &str,
    fs: Arc<dyn FileSystem>,
    cx: &Context,
    options: JsonlStorageOptions,
  ) -> Result<Self, StorageError> {
    let absolute = Self::prepare_directory(directory, &*fs, cx).await?;
    Self::open_prepared(absolute, fs, cx, options, Writer::External, None).await
  }

  pub(super) async fn prepare_directory(
    directory: &str,
    fs: &dyn FileSystem,
    cx: &Context,
  ) -> Result<String, StorageError> {
    let absolute = fs
      .absolute_path(directory, cx)
      .await
      .map_err(|error| failed(error_from_file("path resolution", error)))?;
    fs.create_dir(&absolute, CreateDirOptions { recursive: true }, cx)
      .await
      .map_err(|error| failed(error_from_file("directory creation", error)))?;
    Ok(absolute)
  }

  pub(super) async fn open_prepared(
    absolute: String,
    fs: Arc<dyn FileSystem>,
    cx: &Context,
    options: JsonlStorageOptions,
    writer: Writer,
    check: Option<Check<'_>>,
  ) -> Result<Self, StorageError> {
    let (plan, opening) = Plan::open(options.fsync).map_err(failed)?;
    let main_path = fs
      .join_path(&[absolute.as_str(), MAIN_FILE], cx)
      .await
      .map_err(|error| failed(error_from_file("path join", error)))?;
    let storage = Self {
      fs,
      directory: absolute,
      main_path,
      fsync: options.fsync,
      memory: MemoryStorage::new(),
      state: Mutex::new(State {
        writer,
        history: match options.history {
          CommitHistory::Drop | CommitHistory::StateTree => None,
          CommitHistory::Keep => Some(Vec::new()),
        },
        tree_history: (options.history == CommitHistory::StateTree).then(TreeHistory::default),
        ..State::default()
      }),
      plan: Mutex::new(plan),
      commit_lock: AsyncMutex::new(()),
    };
    storage
      .run_plan(&opening, None, cx)
      .await
      .map_err(StorageError::Failed)?;
    Self::recover(
      &*storage.fs,
      &storage.directory,
      &storage.main_path,
      &storage.memory,
      replay::Target::Writable(&storage, check),
      cx,
    )
    .await?;
    Ok(storage)
  }

  pub fn take_history(&self) -> Vec<HistoryCommit> {
    self.lock().history.take().unwrap_or_default()
  }

  #[must_use]
  pub fn take_tree_history(&self) -> TreeHistory {
    self.lock().tree_history.take().unwrap_or_default()
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, State> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn record_commit(&self, seq: Seq, writes: &[StorageWrite]) {
    let mut state = self.lock();
    if let Some(history) = &mut state.history {
      history.push(HistoryCommit {
        seq,
        writes: writes.to_vec(),
      });
    } else if let Some(history) = &mut state.tree_history {
      history.push(seq, writes);
    }
  }

  async fn commit_writes(
    &self,
    writes: &[StorageWrite],
    cx: &Context,
  ) -> Result<Seq, StorageError> {
    let _serialized = self.commit_lock.lock().await;
    self.assert_usable()?;
    let prepared = self.memory.prepare_commit(writes, None)?;
    let (encoded, changes) = Self::encode_commit(&prepared)?;
    let reclamations = self.plan_reclamations(&changes, &encoded);
    let paths = try_join_all(
      encoded
        .sidecars
        .iter()
        .map(|(file, _)| Self::resolve_file(&*self.fs, &self.directory, file, cx)),
    )
    .await?;

    let publication = Publication {
      storage: self,
      settled: false,
    };
    let durable: Vec<bool> = {
      let state = self.lock();
      encoded
        .sidecars
        .iter()
        .map(|(file, _)| state.durable_entries.contains(file))
        .collect()
    };
    let planned = self
      .plan
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .commit(&durable);
    let acts = planned.map_err(|error| self.poison(Arc::new(error)))?;
    let commit = Publish {
      encoded: &encoded,
      paths: &paths,
    };
    // An fsync storage acknowledges a commit only once its marker is
    // durable; the same flush authorizes the reclamation below.
    let acked = self
      .run_plan(&acts, Some(&commit), cx)
      .await
      .map_err(|cause| self.poison(cause))?;
    if !acked {
      return Err(self.poison(plan_cause(JsonlPlanError(
        "a commit's plan acknowledges nothing".to_owned(),
      ))));
    }
    let seq = prepared.apply_owned();
    changes.adopt(&mut self.lock());
    self.record_commit(seq, writes);
    self.reclaim_sidecars(&reclamations, cx).await;
    publication.settle();
    Ok(seq)
  }

  async fn run_plan(
    &self,
    acts: &[Act],
    commit: Option<&Publish<'_>>,
    cx: &Context,
  ) -> Result<bool, Cause> {
    let mut acked = false;
    for &step in acts {
      match step {
        Act::FlushParent => {
          if let Some(parent) = Path::new(&self.directory).parent().and_then(Path::to_str) {
            self
              .flush_directory(parent, "flush of the parent directory", cx)
              .await?;
          }
        }
        Act::AppendSide(index) => {
          let (file, content, path) = require_publish(commit, step)?.sidecar(step, index)?;
          self
            .append_file(path, content.as_bytes(), format!("append to {file}"), cx)
            .await?;
        }
        Act::FlushSide(index) => {
          let (file, _, path) = require_publish(commit, step)?.sidecar(step, index)?;
          self
            .flush_file(path, format!("flush of {file}"), cx)
            .await?;
        }
        Act::FlushDir => {
          self
            .flush_directory(&self.directory, "flush of the storage directory", cx)
            .await?;
          if let Some(commit) = commit {
            self
              .lock()
              .durable_entries
              .extend(commit.encoded.sidecars.iter().map(|(file, _)| file.clone()));
          }
        }
        Act::AppendMain => {
          let marker = &require_publish(commit, step)?.encoded.marker;
          self
            .append_file(
              &self.main_path,
              marker.as_bytes(),
              format!("append to {MAIN_FILE}"),
              cx,
            )
            .await?;
        }
        Act::FlushMain => {
          self
            .flush_file(&self.main_path, format!("flush of {MAIN_FILE}"), cx)
            .await?;
        }
        Act::Ack => acked = true,
      }
    }
    Ok(acked)
  }

  fn encode_commit(
    prepared: &PreparedMemoryCommit,
  ) -> Result<(EncodedCommit, SidecarChanges), StorageError> {
    let seq = i64::try_from(prepared.seq().get()).map_err(failed)?;
    let mut main_writes = Vec::with_capacity(prepared.writes().len());
    let mut changes = SidecarChanges::default();
    let mut sidecars: IndexMap<String, String> = IndexMap::new();
    let mut next_ordinal: i64 = 0;
    let mut bytes = 0;
    let mut add_sidecar = |file: String, payload: JsonValue| -> Result<i64, StorageError> {
      let ordinal = next_ordinal;
      next_ordinal += 1;
      let record = object([
        ("format", number(1)),
        ("type", "record".into()),
        ("seq", number(seq)),
        ("ordinal", number(ordinal)),
        ("payload", payload),
      ]);
      let content = sidecars.entry(file).or_default();
      let start = content.len();
      append_json_line(content, &record);
      let size = content.len() - start;
      replay::check_encoded(seq, size)?;
      bytes += size;
      replay::check_commit(seq, bytes)?;
      Ok(ordinal)
    };

    for (index, write) in prepared.writes().iter().enumerate() {
      let write = to_json(write).map_err(failed)?;
      let kind = type_of(&write);
      if matches!(kind, Some("conversation" | "entry" | "submission")) {
        main_writes.push(write);
      } else if kind == Some("document.retire") {
        if let Some(id) = safe_integer(get(&write, "id")) {
          changes.retired.insert(id);
        }
        main_writes.push(write);
      } else if kind == Some("task") {
        let value = &write["value"];
        let terminal = is_terminal(value);
        let id = &value["id"];
        let task_id = safe_integer(Some(id));
        if let Some(id) = task_id {
          changes.final_tasks.insert(id, terminal);
        }
        if terminal {
          main_writes.push(write);
        } else {
          // The serialized task write is already the complete sidecar payload.
          let id = id.clone();
          let ordinal = add_sidecar(Sidecar::Task(task_id.unwrap_or(0)).file_name(), write)?;
          main_writes.push(object([
            ("type", "task.sidecar".into()),
            ("id", id),
            ("ordinal", number(ordinal)),
          ]));
        }
      } else if matches!(kind, Some("document.create" | "document.change")) {
        let content = &write["content"];
        // Copied bases use kind-first order; declared bases are version-first.
        let content = if prepared.is_resolved_copy(index) {
          object([
            ("kind", content["kind"].clone()),
            ("version", content["version"].clone()),
            ("value", content["value"].clone()),
          ])
        } else {
          content.clone()
        };
        main_writes.push(changes.document_marker(&write, content, &mut add_sidecar)?);
      }
      // Prepared commits contain no `document.copy`; the TS switch
      // has no other cases.
    }

    let marker = object([
      ("format", number(1)),
      ("type", "commit".into()),
      ("seq", number(seq)),
      ("writes", JsonValue::Array(Arc::new(main_writes))),
    ]);
    let mut line = String::new();
    append_json_line(&mut line, &marker);
    replay::check_encoded(seq, line.len())?;
    replay::check_commit(seq, bytes + line.len())?;
    Ok((
      EncodedCommit {
        marker: line,
        sidecars,
      },
      changes,
    ))
  }

  fn plan_reclamations<'a>(
    &self,
    changes: &SidecarChanges,
    encoded: &'a EncodedCommit,
  ) -> IndexMap<String, &'a str> {
    let state = self.lock();
    let is_current_only_document =
      |id: i64| state.current_only_documents.contains(&id) || changes.current_only.contains(&id);
    let mut replacements: IndexMap<String, &str> = IndexMap::new();
    replacements.extend(
      changes
        .retired
        .iter()
        .filter(|&&id| is_current_only_document(id))
        .map(|&id| (Sidecar::Document(id).file_name(), "")),
    );
    replacements.extend(
      changes
        .bases
        .iter()
        .filter(|&&id| is_current_only_document(id) && !changes.retired.contains(&id))
        .filter_map(|&id| {
          let file = Sidecar::Document(id).file_name();
          encoded
            .sidecars
            .get(&file)
            .map(|content| (file, content.as_str()))
        }),
    );
    replacements.extend(changes.final_tasks.iter().filter_map(|(&id, &terminal)| {
      if !terminal {
        return None;
      }
      let file = Sidecar::Task(id).file_name();
      (state.live_task_sidecars.contains(&id) || encoded.sidecars.contains_key(&file))
        .then_some((file, ""))
    }));
    replacements
  }

  async fn reclaim_sidecars(&self, replacements: &IndexMap<String, impl AsRef<str>>, cx: &Context) {
    for (file, content) in replacements {
      self.replace_sidecar(file, content.as_ref(), cx).await;
    }
  }

  async fn replace_sidecar(&self, file: &str, content: &str, cx: &Context) {
    let Ok(path) = self
      .fs
      .join_path(&[self.directory.as_str(), file], cx)
      .await
    else {
      return;
    };
    self.lock().durable_entries.remove(file);
    if content.is_empty() {
      let _ = self.fs.remove(&path, REMOVE_FILE, cx).await;
      return;
    }
    if self
      .publish_staged(file, &path, Staged::Commit(content), cx)
      .await
    {
      self.lock().durable_entries.insert(file.to_owned());
    }
  }

  async fn append_file(
    &self,
    path: &str,
    content: &[u8],
    action: String,
    cx: &Context,
  ) -> Result<(), Cause> {
    self
      .fs
      .append_file(path, content, cx)
      .await
      .map_err(|error| file_cause(action, error))
  }

  async fn flush_directory(
    &self,
    path: &str,
    action: &'static str,
    cx: &Context,
  ) -> Result<(), Cause> {
    self
      .fs
      .flush_directory(path, cx)
      .await
      .map_err(|error| file_cause(action, error))
  }

  async fn flush_file(&self, path: &str, action: String, cx: &Context) -> Result<(), Cause> {
    self
      .fs
      .flush_file(path, cx)
      .await
      .map_err(|error| file_cause(action, error))
  }

  async fn publish_staged(
    &self,
    file: &str,
    path: &str,
    content: Staged<'_>,
    cx: &Context,
  ) -> bool {
    let temporary_name = format!("{file}{RECLAIM_SUFFIX}");
    let Ok(temporary_path) = self
      .fs
      .join_path(&[self.directory.as_str(), temporary_name.as_str()], cx)
      .await
    else {
      return false;
    };
    let staged = match content {
      Staged::Commit(text) => self
        .fs
        .write_file(&temporary_path, text.as_bytes(), cx)
        .await
        .is_ok(),
      Staged::Recovered(range) => self.stage_range(path, &temporary_path, range, cx).await,
    };
    if !staged {
      return false;
    }
    if self.fsync && self.fs.flush_file(&temporary_path, cx).await.is_err() {
      return false;
    }
    if self
      .fs
      .rename_file(&temporary_path, path, cx)
      .await
      .is_err()
    {
      return false;
    }
    self.fsync
      && self
        .flush_directory(&self.directory, "flush of the storage directory", cx)
        .await
        .is_ok()
  }

  async fn resolve_file(
    fs: &dyn FileSystem,
    directory: &str,
    file: &str,
    cx: &Context,
  ) -> Result<String, StorageError> {
    fs.join_path(&[directory, file], cx)
      .await
      .map_err(|error| failed(error_from_file("path join", error)))
  }

  fn read<'a, T: 'a>(
    &'a self,
    read: impl FnOnce(&'a MemoryStorage) -> BoxFuture<'a, Result<T, StorageError>> + Send + 'a,
  ) -> BoxFuture<'a, Result<T, StorageError>> {
    Box::pin(async move {
      self.assert_usable()?;
      read(&self.memory).await
    })
  }

  fn poison(&self, cause: Cause) -> StorageError {
    let mut state = self.lock();
    let poison = state
      .poison
      .get_or_insert_with(|| Arc::new(JsonlStoragePoisonedError { cause }))
      .clone();
    StorageError::Failed(poison)
  }

  fn assert_usable(&self) -> Result<(), StorageError> {
    let state = self.lock();
    if matches!(state.writer, Writer::Closed) {
      return Err(failed(ClosedError));
    }
    if let Some(poison) = &state.poison {
      return Err(StorageError::Failed(poison.clone()));
    }
    Ok(())
  }
}

enum Staged<'a> {
  Commit(&'a str),
  Recovered(std::ops::Range<usize>),
}

fn file_numeric_id(file: &str) -> Option<i64> {
  let stem = file.strip_suffix(JSONL_SUFFIX)?;
  let digits = &stem[stem.find('-')? + 1..];
  let number: f64 = digits.parse().ok()?;
  safe_integer(Some(&JsonValue::try_from(number).ok()?))
}

fn byte_size(size: usize) -> f64 {
  // File sizes stay far below 2^53.
  #[allow(clippy::cast_precision_loss)]
  let size = size as f64;
  size
}

fn decode_line(bytes: &[u8]) -> Result<&str, std::str::Utf8Error> {
  let text = std::str::from_utf8(bytes)?;
  Ok(text.strip_prefix('\u{FEFF}').unwrap_or(text))
}

impl Storage for JsonlStorage {
  fn commit<'a>(
    &'a self,
    writes: &'a [StorageWrite],
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Seq, StorageError>> {
    Box::pin(self.commit_writes(writes, cx))
  }

  fn mint_id(&self) -> BoxFuture<'_, Result<u64, StorageError>> {
    self.read(Storage::mint_id)
  }

  fn conversation<'a>(
    &'a self,
    id: ConversationId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<ConversationRecord>, StorageError>> {
    self.read(move |store| store.conversation(id, cx))
  }

  fn scan_conversations<'a>(
    &'a self,
    query: &'a ConversationQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<ConversationRecord>, StorageError>> {
    self.read(move |store| store.scan_conversations(query, limit, cursor, cx))
  }

  fn entry<'a>(
    &'a self,
    id: EntryId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<StoredEntry>, StorageError>> {
    self.read(move |store| store.entry(id, cx))
  }

  fn entry_in<'a>(
    &'a self,
    conversation_id: ConversationId,
    id: EntryId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<StoredEntry>, StorageError>> {
    self.read(move |store| store.entry_in(conversation_id, id, cx))
  }

  fn find_latest_head_marker<'a>(
    &'a self,
    conversation_id: ConversationId,
    at_or_before_entry_id: Option<EntryId>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<EntryRecord>, StorageError>> {
    self
      .read(move |store| store.find_latest_head_marker(conversation_id, at_or_before_entry_id, cx))
  }

  fn scan_entries<'a>(
    &'a self,
    query: &'a EntryQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<EntryRecord>, StorageError>> {
    self.read(move |store| store.scan_entries(query, limit, cursor, cx))
  }

  fn task<'a>(
    &'a self,
    id: TaskId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<AnyTaskRecord>, StorageError>> {
    self.read(move |store| store.task(id, cx))
  }

  fn scan_tasks<'a>(
    &'a self,
    query: &'a TaskQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<AnyTaskRecord>, StorageError>> {
    self.read(move |store| store.scan_tasks(query, limit, cursor, cx))
  }

  fn submission<'a>(
    &'a self,
    id: SubmissionId,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<SubmissionRecord>, StorageError>> {
    self.read(move |store| store.submission(id, cx))
  }

  fn scan_submissions<'a>(
    &'a self,
    query: &'a SubmissionQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<SubmissionRecord>, StorageError>> {
    self.read(move |store| store.scan_submissions(query, limit, cursor, cx))
  }

  fn submission_by_request<'a>(
    &'a self,
    conversation_id: ConversationId,
    request_id: &'a str,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<SubmissionRecord>, StorageError>> {
    self.read(move |store| store.submission_by_request(conversation_id, request_id, cx))
  }

  fn find_document<'a>(
    &'a self,
    address: &'a DocumentAddress,
    at: DocumentPoint,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<DocumentRecord>, StorageError>> {
    self.read(move |store| store.find_document(address, at, cx))
  }

  fn document<'a>(
    &'a self,
    id: DocumentId,
    at: DocumentPoint,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Option<StoredDocument>, StorageError>> {
    self.read(move |store| store.document(id, at, cx))
  }

  fn scan_documents<'a>(
    &'a self,
    query: &'a DocumentQuery,
    limit: usize,
    cursor: Option<&'a Cursor>,
    cx: &'a Context,
  ) -> BoxFuture<'a, Result<Page<DocumentRecord>, StorageError>> {
    self.read(move |store| store.scan_documents(query, limit, cursor, cx))
  }

  fn close<'a>(&'a self, cx: &'a Context) -> BoxFuture<'a, Result<(), StorageError>> {
    Box::pin(async move {
      let _serialized = self.commit_lock.lock().await;
      {
        let mut state = self.lock();
        if matches!(state.writer, Writer::Closed) {
          return Ok(());
        }
        state.writer = Writer::Closed;
      }
      self.memory.close(cx).await
    })
  }
}
