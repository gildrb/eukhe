//! Portable JSONL implementation of the storage contract. Port of
//! `storage/jsonl/storage.ts`.
//!
//! `main.jsonl` holds one commit marker per line; non-terminal task records and
//! document contents live in `task-<id>.jsonl` / `doc-<id>.jsonl` sidecars that
//! a marker confirms by `(seq, ordinal)`. Writes are classified on their JSON
//! form, exactly as the TS backend sees its JS objects.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use super::plan::{self, Act, Plan, Tail};
use crate::env::{CreateDirOptions, FileError, FileErrorCode, FileKind, FileSystem, RemoveOptions};
use crate::errors::StorageError;
use crate::storage::scan::safe_integer;
use crate::storage::{MemoryStorage, PreparedMemoryCommit};
use crate::types::{
    AnyTaskRecord, ConversationId, ConversationQuery, ConversationRecord, Cursor, DocumentAddress,
    DocumentId, DocumentPoint, DocumentQuery, DocumentRecord, EntryId, EntryQuery, EntryRecord,
    Page, Seq, Storage, StorageWrite, StoredDocument, StoredEntry, SubmissionId, SubmissionQuery,
    SubmissionRecord, TaskId, TaskQuery,
};
use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, to_json, JsonObject, JsonValue};
use futures::future::{try_join_all, BoxFuture};
use futures::lock::Mutex as AsyncMutex;
use indexmap::{IndexMap, IndexSet};

const FORMAT_VERSION: f64 = 1.0;
const MAIN_FILE: &str = "main.jsonl";
const RECLAIM_SUFFIX: &str = ".reclaim";
const JSONL_SUFFIX: &str = ".jsonl";

type Cause = Arc<dyn Error + Send + Sync + 'static>;

/// Options of [`JsonlStorage::open`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JsonlStorageOptions {
    /// Flush every affected sidecar before appending the main marker. Defaults
    /// to false.
    pub fsync: bool,
    /// Keep the committed history for [`JsonlStorage::take_history`].
    /// Defaults to [`CommitHistory::Drop`].
    pub history: CommitHistory,
}

/// What [`JsonlStorage`] does with its committed history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommitHistory {
    /// Keep no commit.
    #[default]
    Drop,
    /// Keep each commit that open replays, and each later commit, until
    /// [`JsonlStorage::take_history`] takes them.
    Keep,
}

/// One commit of the history: its sequence and its writes. A replayed
/// commit has the writes as recovery rebuilds them: recovery drops the
/// sidecar states of a task before its terminal record, and document
/// contents that a later base replaces.
#[derive(Clone, Debug, PartialEq)]
pub struct HistoryCommit {
    /// The commit's sequence.
    pub seq: Seq,
    /// The writes, in commit order.
    pub writes: Vec<StorageWrite>,
}

/// Committed JSONL data that cannot be recovered (TS `JsonlCorruptionError`).
#[derive(Clone, Debug, thiserror::Error)]
#[error("{message}")]
pub struct JsonlCorruptionError {
    message: String,
    #[source]
    cause: Option<Cause>,
}

impl JsonlCorruptionError {
    /// The JS `error.name`.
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

    /// The error message.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The JS `error.cause`.
    #[must_use]
    pub fn cause(&self) -> Option<&Cause> {
        self.cause.as_ref()
    }
}

/// A publication I/O failure left the files in an unknown state; every later
/// call fails with the same error until the storage is reopened (TS
/// `JsonlStoragePoisonedError`).
#[derive(Clone, Debug, thiserror::Error)]
#[error("JSONL storage is poisoned and must be reopened")]
pub struct JsonlStoragePoisonedError {
    #[source]
    cause: Cause,
}

impl JsonlStoragePoisonedError {
    /// The JS `error.name`.
    pub const NAME: &'static str = "JsonlStoragePoisonedError";

    /// The failure that poisoned the storage.
    #[must_use]
    pub fn cause(&self) -> &Cause {
        &self.cause
    }
}

/// A filesystem failure of one JSONL action: the TS `errorFromFile` error
/// (`JSONL <action> failed: <message>`, caused by the [`FileError`]).
#[derive(Clone, Debug, thiserror::Error)]
#[error("JSONL {action} failed: {}", .cause.message)]
pub struct JsonlFileError {
    action: String,
    #[source]
    cause: FileError,
}

impl JsonlFileError {
    /// The failed file operation.
    #[must_use]
    pub fn cause(&self) -> &FileError {
        &self.cause
    }
}

/// A commit future was dropped after it began writing files, so they hold a
/// publication of unknown extent; the storage is poisoned with this cause.
#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("JSONL commit was cancelled during publication")]
pub struct JsonlCommitCancelledError;

/// The TS `throw new Error("JsonlStorage is closed")`.
#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("JsonlStorage is closed")]
struct ClosedError;

/// An answer of the compiled core's rules (`bend/log.bend`) this storage
/// cannot act on: a step that names a sidecar file or a marker the commit
/// does not have, a commit plan with no ack, an open of a file refused or
/// cut past its end. Only an inconsistent build answers one.
#[derive(Clone, Debug, thiserror::Error)]
#[error("JSONL plan: {0}")]
struct JsonlPlanError(String);

/// Why a step of a plan failed.
enum StepFailure {
    File(JsonlFileError),
    Plan(JsonlPlanError),
}

impl From<JsonlFileError> for StepFailure {
    fn from(error: JsonlFileError) -> Self {
        StepFailure::File(error)
    }
}

impl From<JsonlPlanError> for StepFailure {
    fn from(error: JsonlPlanError) -> Self {
        StepFailure::Plan(error)
    }
}

/// What the steps of a commit's plan act on: its sidecar files, their
/// paths, and its marker.
struct Publish<'a> {
    encoded: &'a EncodedCommit,
    paths: &'a [String],
}

impl Publish<'_> {
    /// The commit's sidecar file at `index`: its name, its records, its path.
    fn sidecar(&self, step: Act, index: usize) -> Result<(&str, &str, &str), JsonlPlanError> {
        let (Some((file, content)), Some(path)) = (
            self.encoded.sidecars.get_index(index),
            self.paths.get(index),
        ) else {
            return Err(JsonlPlanError(format!(
                "{step:?} names no sidecar file of the commit"
            )));
        };
        Ok((file, content, path))
    }
}

fn error_from_file(action: impl Into<String>, error: FileError) -> JsonlFileError {
    JsonlFileError {
        action: action.into(),
        cause: error,
    }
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

fn status_of(task: &JsonValue) -> Option<&str> {
    get(task, "state")
        .and_then(|state| get(state, "status"))
        .and_then(JsonValue::as_str)
}

fn is_terminal(task: &JsonValue) -> bool {
    status_of(task) == Some("terminal")
}

/// `^(?:doc|task)-(?:0|[1-9]\d*)\.jsonl$`.
fn is_sidecar_file_name(name: &str) -> bool {
    name.strip_suffix(JSONL_SUFFIX).is_some_and(is_sidecar_stem)
}

/// `^(?:doc|task)-(?:0|[1-9]\d*)\.jsonl\.reclaim$`.
fn is_reclaim_file_name(name: &str) -> bool {
    name.strip_suffix(RECLAIM_SUFFIX)
        .is_some_and(is_sidecar_file_name)
}

fn is_sidecar_stem(stem: &str) -> bool {
    let Some(digits) = stem
        .strip_prefix("doc-")
        .or_else(|| stem.strip_prefix("task-"))
    else {
        return false;
    };
    digits == "0"
        || (!digits.is_empty()
            && !digits.starts_with('0')
            && digits.bytes().all(|byte| byte.is_ascii_digit()))
}

/// TS `isCurrentOnly` on a JSON `DocumentCreate`.
fn is_current_only(record: &JsonValue) -> bool {
    let scope_kind = get(record, "scope")
        .and_then(|scope| get(scope, "kind"))
        .and_then(JsonValue::as_str);
    let history = get(record, "history").and_then(JsonValue::as_str);
    scope_kind != Some("conversation") || history == Some("latest")
}

/// An indexed slot holds the parsed record until a marker confirms it.
/// A consumed slot is distinct from a missing (possibly reclaimed) record.
type RecordIndex<'a> = HashMap<(Sidecar, i64, i64), Option<&'a SidecarRecord>>;

fn json_line(value: &JsonValue) -> String {
    format!("{value}\n")
}

/// A `document.create` that `MemoryStorage` resolved from a `document.copy`:
/// TS builds its content as the literal `{ kind: "base", version, value }`,
/// so its keys serialize kind-first.
fn resolved_copy_json(mut write: JsonValue) -> JsonValue {
    let Some(content) = get(&write, "content") else {
        return write;
    };
    let reordered = object([
        (
            "kind",
            get(content, "kind").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "version",
            get(content, "version").cloned().unwrap_or(JsonValue::Null),
        ),
        (
            "value",
            get(content, "value").cloned().unwrap_or(JsonValue::Null),
        ),
    ]);
    if let Some(fields) = write.as_object_mut() {
        fields.insert("content", reordered);
    }
    write
}

fn object<const N: usize>(entries: [(&str, JsonValue); N]) -> JsonValue {
    JsonValue::Object(Arc::new(entries.into_iter().collect::<JsonObject>()))
}

fn number(value: i64) -> JsonValue {
    // Ids, sequences, and ordinals are safe integers.
    JsonValue::try_from(value).unwrap_or(JsonValue::Null)
}

/// One operation of a validated commit marker.
#[derive(Clone, Debug)]
enum MainOperation {
    /// `conversation`, `entry`, or `submission`: replayed as written.
    Record(JsonValue),
    /// A terminal task, inline in the marker.
    Task {
        id: i64,
        write: JsonValue,
    },
    TaskSidecar {
        id: i64,
        ordinal: i64,
    },
    Document {
        /// A creation carries the record; a change names just the ID.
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
    /// The sidecar file (`doc-<id>.jsonl` / `task-<id>.jsonl`) that holds
    /// this sidecar's records.
    fn file_name(self) -> String {
        let (kind, id) = match self {
            Self::Task(id) => ("task", id),
            Self::Document(id) => ("doc", id),
        };
        format!("{kind}-{id}{JSONL_SUFFIX}")
    }

    fn from_file(file: &str) -> Option<Self> {
        let id = file_numeric_id(file)?;
        Some(if file.starts_with("task-") {
            Self::Task(id)
        } else {
            Self::Document(id)
        })
    }
}

#[derive(Clone, Debug)]
struct SidecarRecord {
    /// The parsed line, re-serialized verbatim when reclamation retains it.
    raw: JsonValue,
    seq: i64,
    ordinal: i64,
    sidecar: Sidecar,
    /// Task value or document content according to `sidecar`.
    value: JsonValue,
}

impl SidecarRecord {
    fn position(&self) -> (i64, i64) {
        (self.seq, self.ordinal)
    }
}

#[derive(Clone, Debug)]
struct ParsedLine<T> {
    value: T,
    start: usize,
}

#[derive(Clone, Debug)]
struct ParsedFile<T> {
    path: String,
    lines: Vec<ParsedLine<T>>,
}

#[derive(Clone, Debug)]
struct EncodedCommit {
    marker: String,
    /// File name → appended text, in first-write order.
    sidecars: IndexMap<String, String>,
}

/// Classify the writes once, before publication. Reclamation uses the
/// candidate state, but it becomes the store's state only after the ack.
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
        kind: &str,
        write: &JsonValue,
        add_sidecar: impl FnOnce(String, JsonValue) -> i64,
    ) -> JsonValue {
        let content = get(write, "content").cloned().unwrap_or(JsonValue::Null);
        let record = get(write, "record");
        let id = get(record.unwrap_or(write), "id")
            .cloned()
            .unwrap_or(JsonValue::Null);
        let numeric = safe_integer(Some(&id));
        let field = if let Some(record) = record {
            if let Some(id) = numeric.filter(|_| is_current_only(record)) {
                self.current_only.insert(id);
            }
            ("record", record.clone())
        } else {
            if let Some(id) = numeric
                .filter(|_| get(&content, "kind").and_then(JsonValue::as_str) == Some("base"))
            {
                self.bases.insert(id);
            }
            ("id", id.clone())
        };
        let ordinal = add_sidecar(
            Sidecar::Document(numeric.unwrap_or(0)).file_name(),
            object([
                ("type", "document".into()),
                ("id", id),
                ("content", content),
            ]),
        );
        object([("type", kind.into()), field, ("ordinal", number(ordinal))])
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

fn validate_main_operation(
    value: &JsonValue,
    description: &str,
) -> Result<MainOperation, StorageError> {
    let invalid = |what: &str| corruption(format!("Invalid {what} in {description}"));
    let kind = type_of(value).ok_or_else(|| invalid("write"))?;
    let id = || safe_integer(get(value, "id"));
    let sidecar = || id().zip(ordinal(value));
    match kind {
        "conversation" | "entry" | "submission" => with_id(get(value, "value"))
            .map(|_| MainOperation::Record(value.clone()))
            .ok_or_else(|| invalid(&format!("{kind} write"))),
        "task" => task_value(value)
            .filter(|(task, _)| is_terminal(task))
            .map(|(_, id)| MainOperation::Task {
                id,
                write: value.clone(),
            })
            .ok_or_else(|| invalid("terminal task write")),
        "document.retire" => id()
            .map(|id| MainOperation::DocumentRetire {
                id,
                write: value.clone(),
            })
            .ok_or_else(|| invalid("document retirement")),
        "task.sidecar" => sidecar()
            .map(|(id, ordinal)| MainOperation::TaskSidecar { id, ordinal })
            .ok_or_else(|| invalid("task sidecar write")),
        "document.create" => with_id(get(value, "record"))
            .zip(ordinal(value))
            .map(|((record, id), ordinal)| MainOperation::Document {
                id,
                record: Some(record.clone()),
                ordinal,
            })
            .ok_or_else(|| invalid("document creation")),
        "document.change" => sidecar()
            .map(|(id, ordinal)| MainOperation::Document {
                id,
                record: None,
                ordinal,
            })
            .ok_or_else(|| invalid("document change")),
        _ => Err(corruption(format!("Unknown write type in {description}"))),
    }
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
    match get(content, "kind").and_then(JsonValue::as_str) {
        Some("base") if is_object(get(content, "value")) => Ok(content),
        Some("delta") if get(content, "ops").is_some_and(JsonValue::is_array) => Ok(content),
        _ => Err(invalid()),
    }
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
    let (sidecar, data) = match payload_type {
        "task" => {
            let (task, id) = task_value(payload)
                .filter(|(task, _)| !is_terminal(task))
                .ok_or_else(|| corruption(format!("Invalid live task record in {description}")))?;
            (Sidecar::Task(id), task)
        }
        "document" => {
            let id = safe_integer(get(payload, "id"))
                .ok_or_else(|| corruption(format!("Invalid document record in {description}")))?;
            let content = document_content(get(payload, "content"), &description)?;
            (Sidecar::Document(id), content)
        }
        _ => {
            return Err(corruption(format!(
                "Unknown sidecar record type in {description}"
            )))
        }
    };
    Ok(SidecarRecord {
        value: data.clone(),
        raw: value,
        seq,
        ordinal,
        sidecar,
    })
}

/// Mutable bookkeeping; never locked across an `.await`.
#[derive(Default)]
struct State {
    closed: bool,
    poison: Option<Arc<JsonlStoragePoisonedError>>,
    current_only_documents: HashSet<i64>,
    live_task_sidecars: HashSet<i64>,
    /// Sidecar files whose directory entries this fsync storage made
    /// durable (the plan keeps `main.jsonl`'s).
    durable_entries: HashSet<String>,
    /// The replayed commits, while [`CommitHistory::Keep`] keeps them.
    history: Option<Vec<HistoryCommit>>,
}

/// Poisons the storage unless the commit that armed it settles: a commit
/// future dropped once it has begun writing files leaves records that no
/// later commit may reuse the sequence or ordinals of.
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
            // Keeps the cause of an I/O failure that already poisoned it.
            self.storage.poison(JsonlCommitCancelledError);
        }
    }
}

/// Portable JSONL implementation of the storage contract.
pub struct JsonlStorage {
    fs: Arc<dyn FileSystem>,
    directory: String,
    main_path: String,
    fsync: bool,
    memory: MemoryStorage,
    state: Mutex<State>,
    /// The compiled core's plan of this storage's steps; never locked
    /// across an `.await`.
    plan: Mutex<Plan>,
    /// Held across each whole commit: one commit prepares against the state
    /// its predecessor applied, and none appends while another reclaims.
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
    /// Open or create a JSONL storage directory using the supplied filesystem.
    ///
    /// # Errors
    /// Fails when the directory cannot be prepared or read, or when its
    /// committed data is corrupt ([`JsonlCorruptionError`]).
    pub async fn open(
        directory: &str,
        fs: Arc<dyn FileSystem>,
        cx: &Context,
        options: JsonlStorageOptions,
    ) -> Result<Self, StorageError> {
        let absolute = fs
            .absolute_path(directory, cx)
            .await
            .map_err(|error| failed(error_from_file("path resolution", error)))?;
        fs.create_dir(&absolute, CreateDirOptions { recursive: true }, cx)
            .await
            .map_err(|error| failed(error_from_file("directory creation", error)))?;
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
                history: match options.history {
                    CommitHistory::Drop => None,
                    CommitHistory::Keep => Some(Vec::new()),
                },
                ..State::default()
            }),
            plan: Mutex::new(plan),
            commit_lock: AsyncMutex::new(()),
        };
        // An fsync storage makes its own directory entry durable too: a
        // power loss must not drop a new storage with acknowledged commits
        // (laws/log.bend, `log_plan_ack_durable`). An open acknowledges no
        // commit.
        if let Err(failure) = storage.run_plan(&opening, None, cx).await {
            return Err(match failure {
                StepFailure::File(error) => failed(error),
                StepFailure::Plan(error) => failed(error),
            });
        }
        storage.recover(cx).await?;
        Ok(storage)
    }

    /// The kept history, in sequence order: the commits that open replayed
    /// and the commits since. It stops keeping: a later call, or a storage
    /// opened with [`CommitHistory::Drop`], returns none.
    pub fn take_history(&self) -> Vec<HistoryCommit> {
        self.lock().history.take().unwrap_or_default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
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
                .map(|(file, _)| self.resolve_file(file, cx)),
        )
        .await?;

        // Armed before the plan: the plan marks main.jsonl's entry durable
        // once its steps run, so a commit dropped from here on poisons.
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
        let acts = planned.map_err(|error| self.poison(error))?;
        let commit = Publish {
            encoded: &encoded,
            paths: &paths,
        };
        // An fsync storage acknowledges a commit only once its marker is
        // durable; the same flush authorizes the reclamation below.
        match self.run_plan(&acts, Some(&commit), cx).await {
            Ok(true) => {}
            Ok(false) => {
                return Err(self.poison(JsonlPlanError(
                    "a commit's plan acknowledges nothing".to_owned(),
                )))
            }
            Err(StepFailure::File(error)) => return Err(self.poison(error)),
            Err(StepFailure::Plan(error)) => return Err(self.poison(error)),
        }
        let seq = prepared.apply();
        changes.adopt(&mut self.lock());
        if let Some(history) = &mut self.lock().history {
            history.push(HistoryCommit {
                seq,
                writes: writes.to_vec(),
            });
        }
        self.reclaim_sidecars(&reclamations, cx).await;
        publication.settle();
        Ok(seq)
    }

    /// Does the steps of a plan of the compiled core in order (`Lg.Act`,
    /// laws/log.bend): the steps of a commit act on its sidecar files and its
    /// marker; a directory flush makes the entries of the commit's sidecar
    /// files durable. Answers whether the plan acknowledges its commit.
    async fn run_plan(
        &self,
        acts: &[Act],
        commit: Option<&Publish<'_>>,
        cx: &Context,
    ) -> Result<bool, StepFailure> {
        let no_commit =
            |step: Act| JsonlPlanError(format!("{step:?} acts on a commit outside one"));
        let mut acked = false;
        for &step in acts {
            match step {
                Act::FlushParent => {
                    // The root directory has no parent and no entry.
                    if let Some(parent) = Path::new(&self.directory).parent().and_then(Path::to_str)
                    {
                        self.flush_directory(parent, "flush of the parent directory", cx)
                            .await?;
                    }
                }
                Act::AppendSide(index) => {
                    let (file, content, path) = commit
                        .ok_or_else(|| no_commit(step))?
                        .sidecar(step, index)?;
                    self.append_file(path, content.as_bytes(), format!("append to {file}"), cx)
                        .await?;
                }
                Act::FlushSide(index) => {
                    let (file, _, path) = commit
                        .ok_or_else(|| no_commit(step))?
                        .sidecar(step, index)?;
                    self.flush_file(path, format!("flush of {file}"), cx)
                        .await?;
                }
                Act::FlushDir => {
                    self.flush_directory(&self.directory, "flush of the storage directory", cx)
                        .await?;
                    if let Some(commit) = commit {
                        self.lock()
                            .durable_entries
                            .extend(commit.encoded.sidecars.iter().map(|(file, _)| file.clone()));
                    }
                }
                Act::AppendMain => {
                    let marker = &commit.ok_or_else(|| no_commit(step))?.encoded.marker;
                    self.append_file(
                        &self.main_path,
                        marker.as_bytes(),
                        format!("append to {MAIN_FILE}"),
                        cx,
                    )
                    .await?;
                }
                Act::FlushMain => {
                    self.flush_file(&self.main_path, format!("flush of {MAIN_FILE}"), cx)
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
        let mut add_sidecar = |file: String, payload: JsonValue| -> i64 {
            let ordinal = next_ordinal;
            next_ordinal += 1;
            let record = object([
                ("format", number(1)),
                ("type", "record".into()),
                ("seq", number(seq)),
                ("ordinal", number(ordinal)),
                ("payload", payload),
            ]);
            sidecars
                .entry(file)
                .or_default()
                .push_str(&json_line(&record));
            ordinal
        };

        for (index, write) in prepared.writes().iter().enumerate() {
            let mut write = to_json(write).map_err(failed)?;
            if prepared.is_resolved_copy(index) {
                write = resolved_copy_json(write);
            }
            match type_of(&write) {
                Some("conversation" | "entry" | "submission") => main_writes.push(write),
                Some("document.retire") => {
                    if let Some(id) = safe_integer(get(&write, "id")) {
                        changes.retired.insert(id);
                    }
                    main_writes.push(write);
                }
                Some("task") => {
                    let value = get(&write, "value").cloned().unwrap_or(JsonValue::Null);
                    let terminal = is_terminal(&value);
                    let task_id = safe_integer(get(&value, "id"));
                    if let Some(id) = task_id {
                        changes.final_tasks.insert(id, terminal);
                    }
                    if terminal {
                        main_writes.push(write);
                    } else {
                        let id = value.get("id").cloned().unwrap_or(JsonValue::Null);
                        let ordinal = add_sidecar(
                            Sidecar::Task(task_id.unwrap_or(0)).file_name(),
                            object([("type", "task".into()), ("value", value)]),
                        );
                        main_writes.push(object([
                            ("type", "task.sidecar".into()),
                            ("id", id),
                            ("ordinal", number(ordinal)),
                        ]));
                    }
                }
                Some(kind @ ("document.create" | "document.change")) => {
                    main_writes.push(changes.document_marker(kind, &write, &mut add_sidecar));
                }
                // Prepared commits contain no `document.copy`; the TS switch
                // has no other cases.
                _ => {}
            }
        }

        let marker = object([
            ("format", number(1)),
            ("type", "commit".into()),
            ("seq", number(seq)),
            ("writes", JsonValue::Array(Arc::new(main_writes))),
        ]);
        Ok((
            EncodedCommit {
                marker: json_line(&marker),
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
        let is_current_only_document = |id: i64| {
            state.current_only_documents.contains(&id) || changes.current_only.contains(&id)
        };
        let mut replacements: IndexMap<String, &str> = IndexMap::new();
        for &id in &changes.retired {
            if is_current_only_document(id) {
                replacements.insert(Sidecar::Document(id).file_name(), "");
            }
        }
        for &id in &changes.bases {
            if !is_current_only_document(id) || changes.retired.contains(&id) {
                continue;
            }
            let file = Sidecar::Document(id).file_name();
            if let Some(content) = encoded.sidecars.get(&file) {
                replacements.insert(file, content);
            }
        }
        for (&id, &terminal) in &changes.final_tasks {
            if !terminal {
                continue;
            }
            let file = Sidecar::Task(id).file_name();
            if state.live_task_sidecars.contains(&id) || encoded.sidecars.contains_key(&file) {
                replacements.insert(file, "");
            }
        }
        replacements
    }

    /// Replace or remove the sidecars `replacements` names. The caller has
    /// made the markers that authorize them durable first (an fsync storage
    /// flushed `main.jsonl`), so a crash cannot resurrect a marker whose
    /// sidecar records are gone. The marker already published this state, so
    /// reclamation is retryable best-effort maintenance: every failure stops
    /// or skips it silently.
    async fn reclaim_sidecars(
        &self,
        replacements: &IndexMap<String, impl AsRef<str>>,
        cx: &Context,
    ) {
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
        // The entry changes: until a directory flush makes the change
        // durable, a commit appending to the file flushes the directory first.
        self.lock().durable_entries.remove(file);
        if content.is_empty() {
            // Best-effort: a sidecar left behind is reclaimed on the next open.
            let _ = self
                .fs
                .remove(
                    &path,
                    RemoveOptions {
                        recursive: false,
                        force: true,
                    },
                    cx,
                )
                .await;
            return;
        }
        if self.publish_staged(file, &path, content, cx).await {
            self.lock().durable_entries.insert(file.to_owned());
        }
    }

    /// Appends one commit record to a JSONL file (`AppendSide`,
    /// `AppendMain`): the one append call of the log, wrapped as the TS
    /// `errorFromFile` error of `action`.
    async fn append_file(
        &self,
        path: &str,
        content: &[u8],
        action: String,
        cx: &Context,
    ) -> Result<(), StepFailure> {
        self.fs
            .append_file(path, content, cx)
            .await
            .map_err(|error| StepFailure::from(error_from_file(action, error)))
    }

    /// Flushes the storage directory (a plan's `FlushParent`, `FlushDir`):
    /// one flush call, wrapped as the TS `errorFromFile` error of `action`.
    async fn flush_directory(
        &self,
        path: &str,
        action: &'static str,
        cx: &Context,
    ) -> Result<(), StepFailure> {
        self.fs
            .flush_directory(path, cx)
            .await
            .map_err(|error| StepFailure::from(error_from_file(action, error)))
    }

    /// Flushes one file (a plan's `FlushSide`, `FlushMain`): the one flush
    /// call, wrapped as the TS `errorFromFile` error of `action`.
    async fn flush_file(
        &self,
        path: &str,
        action: String,
        cx: &Context,
    ) -> Result<(), StepFailure> {
        self.fs
            .flush_file(path, cx)
            .await
            .map_err(|error| StepFailure::from(error_from_file(action, error)))
    }

    /// Publishes a staged reclamation: writes `content` to the temporary
    /// file `file<RECLAIM_SUFFIX>`, renames it into place at `path`, and,
    /// when the storage syncs, flushes the temporary file first and the
    /// storage directory after. The first failed step stops the
    /// publication silently. Answers whether the directory flush, if there
    /// was one, succeeded.
    async fn publish_staged(&self, file: &str, path: &str, content: &str, cx: &Context) -> bool {
        let temporary_name = format!("{file}{RECLAIM_SUFFIX}");
        let Ok(temporary_path) = self
            .fs
            .join_path(&[self.directory.as_str(), temporary_name.as_str()], cx)
            .await
        else {
            return false;
        };
        if self
            .fs
            .write_file(&temporary_path, content.as_bytes(), cx)
            .await
            .is_err()
        {
            return false;
        }
        if self.fsync && self.fs.flush_file(&temporary_path, cx).await.is_err() {
            return false;
        }
        // Best-effort: a leftover temporary file is removed on the next open.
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

    #[allow(clippy::too_many_lines)] // One recovery pass, kept in TS order.
    async fn recover(&self, cx: &Context) -> Result<(), StorageError> {
        let fs = &*self.fs;
        let directory = self.directory.as_str();
        let main = read_lines(fs, &self.main_path, MAIN_FILE, cx, parse_main_marker).await?;
        if !main
            .lines
            .iter()
            .map(|line| line.value.seq)
            .is_sorted_by(|a, b| a < b)
        {
            return Err(corruption(format!(
                "Commit sequence does not strictly increase in {MAIN_FILE}"
            )));
        }

        let listed = fs
            .list_dir(directory, cx)
            .await
            .map_err(|error| failed(error_from_file("directory listing", error)))?;
        for info in &listed {
            if info.kind == FileKind::File && is_reclaim_file_name(&info.name) {
                // Best-effort, like the TS `await fs.remove(...)` whose result is unused.
                let _ = fs
                    .remove(
                        &info.path,
                        RemoveOptions {
                            recursive: false,
                            force: true,
                        },
                        cx,
                    )
                    .await;
            }
        }
        let mut sidecar_files: Vec<&str> = listed
            .iter()
            .filter(|info| info.kind == FileKind::File && is_sidecar_file_name(&info.name))
            .map(|info| info.name.as_str())
            .collect();
        sidecar_files.sort_unstable();

        let mut parsed_files = Vec::with_capacity(sidecar_files.len());
        for file in sidecar_files {
            let path = self.resolve_file(file, cx).await?;
            let parsed = read_lines(fs, &path, file, cx, |text, line| {
                parse_sidecar_record(text, file, line)
            })
            .await?;
            if !parsed
                .lines
                .iter()
                .map(|line| line.value.position())
                .is_sorted_by(|a, b| a < b)
            {
                return Err(corruption(format!(
                    "Sidecar records are out of order in {file}"
                )));
            }
            parsed_files.push((file, Sidecar::from_file(file), parsed));
        }
        let mut record_by_key: RecordIndex<'_> = parsed_files
            .iter()
            .filter_map(|(_, sidecar, parsed)| sidecar.map(|sidecar| (sidecar, parsed)))
            .flat_map(|(sidecar, parsed)| {
                parsed.lines.iter().map(move |line| {
                    (
                        (sidecar, line.value.seq, line.value.ordinal),
                        Some(&line.value),
                    )
                })
            })
            .collect();

        let mut current_only_documents: HashSet<i64> = HashSet::new();
        let mut retired_documents: HashSet<i64> = HashSet::new();
        let mut final_task_is_live: HashMap<i64, bool> = HashMap::new();
        for marker in &main.lines {
            for operation in &marker.value.writes {
                match operation {
                    MainOperation::Document {
                        id,
                        record: Some(record),
                        ..
                    } => {
                        if is_current_only(record) {
                            current_only_documents.insert(*id);
                        }
                    }
                    MainOperation::DocumentRetire { id, .. } => {
                        retired_documents.insert(*id);
                    }
                    MainOperation::Task { id, .. } => {
                        final_task_is_live.insert(*id, false);
                    }
                    MainOperation::TaskSidecar { id, .. } => {
                        final_task_is_live.insert(*id, true);
                    }
                    MainOperation::Record(_) | MainOperation::Document { record: None, .. } => {}
                }
            }
        }
        let retired_current_only: HashSet<i64> = retired_documents
            .intersection(&current_only_documents)
            .copied()
            .collect();

        let mut latest_bases: HashMap<i64, (i64, i64)> = HashMap::new();
        for marker in &main.lines {
            for operation in &marker.value.writes {
                let MainOperation::Document { id, ordinal, .. } = *operation else {
                    continue;
                };
                if !current_only_documents.contains(&id) {
                    continue;
                }
                let key = (Sidecar::Document(id), marker.value.seq, ordinal);
                if let Some(record) = record_by_key.get(&key).copied().flatten().filter(|record| {
                    record.sidecar == Sidecar::Document(id)
                        && get(&record.value, "kind").and_then(JsonValue::as_str) == Some("base")
                }) {
                    let latest = latest_bases.entry(id).or_default();
                    *latest = (*latest).max(record.position());
                }
            }
        }

        for line in &main.lines {
            let marker = &line.value;
            let mut writes: Vec<JsonValue> = Vec::new();
            for operation in &marker.writes {
                match operation {
                    MainOperation::Record(write)
                    | MainOperation::Task { write, .. }
                    | MainOperation::DocumentRetire { write, .. } => writes.push(write.clone()),
                    MainOperation::TaskSidecar { id, ordinal } => {
                        let terminal = final_task_is_live.get(id) == Some(&false);
                        let value = confirm_record(
                            marker.seq,
                            *ordinal,
                            Sidecar::Task(*id),
                            &mut record_by_key,
                            terminal,
                        )?;
                        if let Some(value) = value.filter(|_| !terminal) {
                            writes
                                .push(object([("type", "task".into()), ("value", value.clone())]));
                        }
                    }
                    MainOperation::Document {
                        id,
                        ordinal,
                        record,
                    } => {
                        let reclaimed = retired_current_only.contains(id)
                            || latest_bases
                                .get(id)
                                .is_some_and(|&base| (marker.seq, *ordinal) < base);
                        let content = confirm_record(
                            marker.seq,
                            *ordinal,
                            Sidecar::Document(*id),
                            &mut record_by_key,
                            reclaimed,
                        )?;
                        if let Some(record) = record {
                            if content.is_some_and(|content| {
                                get(content, "kind").and_then(JsonValue::as_str) != Some("base")
                            }) {
                                return Err(corruption(format!(
                                    "Document creation lacks a confirmed base in commit {}",
                                    marker.seq
                                )));
                            }
                            let content =
                                content.filter(|_| !reclaimed).cloned().unwrap_or_else(|| {
                                    object([
                                        ("kind", "base".into()),
                                        ("version", number(1)),
                                        ("value", JsonValue::object()),
                                    ])
                                });
                            writes.push(object([
                                ("type", "document.create".into()),
                                ("record", record.clone()),
                                ("content", content),
                            ]));
                        } else if let (false, Some(content)) = (reclaimed, content) {
                            writes.push(object([
                                ("type", "document.change".into()),
                                ("id", number(*id)),
                                ("content", content.clone()),
                            ]));
                        }
                    }
                }
            }
            self.replay(marker.seq, &writes)?;
        }

        let mut reclamations: IndexMap<String, String> = IndexMap::new();
        for (file, sidecar, parsed) in &parsed_files {
            let is_confirmed = |line: &ParsedLine<SidecarRecord>| {
                sidecar.is_some_and(|sidecar| {
                    record_by_key[&(sidecar, line.value.seq, line.value.ordinal)].is_none()
                })
            };
            let count = parsed
                .lines
                .iter()
                .take_while(|line| is_confirmed(line))
                .count();
            let (committed, tail) = parsed.lines.split_at(count);
            if let Some((first, rest)) = tail.split_first() {
                if rest.iter().any(is_confirmed) {
                    return Err(corruption(format!(
                        "Confirmed record follows an unconfirmed tail in {file}"
                    )));
                }
                fs.truncate_file(&parsed.path, byte_size(first.start), cx)
                    .await
                    .map_err(|error| {
                        failed(error_from_file(format!("tail truncation of {file}"), error))
                    })?;
            }

            let first = match sidecar {
                Some(Sidecar::Task(id)) if final_task_is_live.get(id) == Some(&false) => {
                    committed.len()
                }
                Some(Sidecar::Document(id)) if retired_current_only.contains(id) => committed.len(),
                Some(Sidecar::Document(id)) => {
                    let Some(&base) = latest_bases.get(id) else {
                        continue;
                    };
                    committed.partition_point(|line| line.value.position() < base)
                }
                Some(Sidecar::Task(_)) | None => continue,
            };
            if first > 0 || committed.is_empty() {
                let content = committed[first..]
                    .iter()
                    .map(|line| json_line(&line.value.raw))
                    .collect();
                reclamations.insert((*file).to_owned(), content);
            }
        }
        // The recovered markers may never have been flushed (a crash between
        // the append and its flush): flush them before reclaiming what they
        // authorize. Best-effort like the reclamation itself: a failed flush
        // defers it to the next open.
        let authorized = reclamations.is_empty()
            || !self.fsync
            || fs.flush_file(&self.main_path, cx).await.is_ok();
        if authorized {
            self.reclaim_sidecars(&reclamations, cx).await;
        }

        let mut state = self.lock();
        state.current_only_documents.extend(current_only_documents);
        state.live_task_sidecars.extend(
            final_task_is_live
                .into_iter()
                .filter(|(_, live)| *live)
                .map(|(id, _)| id),
        );
        Ok(())
    }

    /// Apply one recovered commit at its persisted sequence.
    fn replay(&self, seq: i64, writes: &[JsonValue]) -> Result<(), StorageError> {
        let invalid = |cause: Cause| {
            failed(JsonlCorruptionError::caused(
                format!("Invalid committed state at sequence {seq}"),
                cause,
            ))
        };
        let typed = writes
            .iter()
            .map(from_json::<StorageWrite>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| invalid(Arc::new(error)))?;
        let sequence = u64::try_from(seq).map_err(|error| invalid(Arc::new(error)))?;
        let prepared: PreparedMemoryCommit = self
            .memory
            .prepare_commit(&typed, Some(Seq::from_number(sequence)))
            .map_err(|error| invalid(Arc::new(error)))?;
        prepared.apply();
        if let Some(history) = &mut self.lock().history {
            history.push(HistoryCommit {
                seq: Seq::from_number(sequence),
                writes: typed,
            });
        }
        Ok(())
    }

    async fn resolve_file(&self, file: &str, cx: &Context) -> Result<String, StorageError> {
        self.fs
            .join_path(&[self.directory.as_str(), file], cx)
            .await
            .map_err(|error| failed(error_from_file("path join", error)))
    }

    /// Like commits, reads check for closure or poison when first polled,
    /// not when the caller obtains the future.
    fn read<'a, T: 'a>(
        &'a self,
        read: impl FnOnce(&'a MemoryStorage) -> BoxFuture<'a, Result<T, StorageError>> + Send + 'a,
    ) -> BoxFuture<'a, Result<T, StorageError>> {
        Box::pin(async move {
            self.assert_usable()?;
            read(&self.memory).await
        })
    }

    fn poison(&self, cause: impl Error + Send + Sync + 'static) -> StorageError {
        let mut state = self.lock();
        let poison = state
            .poison
            .get_or_insert_with(|| {
                Arc::new(JsonlStoragePoisonedError {
                    cause: Arc::new(cause),
                })
            })
            .clone();
        StorageError::Failed(poison)
    }

    fn assert_usable(&self) -> Result<(), StorageError> {
        let state = self.lock();
        if state.closed {
            return Err(failed(ClosedError));
        }
        if let Some(poison) = &state.poison {
            return Err(StorageError::Failed(poison.clone()));
        }
        Ok(())
    }
}

fn confirm_record<'a>(
    seq: i64,
    ordinal: i64,
    sidecar: Sidecar,
    record_by_key: &mut RecordIndex<'a>,
    optional: bool,
) -> Result<Option<&'a JsonValue>, StorageError> {
    let Some(slot) = record_by_key.get_mut(&(sidecar, seq, ordinal)) else {
        if optional {
            return Ok(None);
        }
        let file = sidecar.file_name();
        return Err(corruption(format!(
            "Missing confirmed sidecar record {file} at sequence {seq}"
        )));
    };
    let Some(record) = slot.take() else {
        return Err(corruption("Sidecar record is confirmed more than once"));
    };
    if record.sidecar != sidecar {
        let kind = match sidecar {
            Sidecar::Task(_) => "task",
            Sidecar::Document(_) => "document",
        };
        return Err(corruption(format!(
            "Confirmed {kind} sidecar data does not match commit {seq}"
        )));
    }
    Ok(Some(&record.value))
}

/// `Number(file.slice(file.indexOf("-") + 1, -".jsonl".length))`; `None` when
/// the number is not a safe integer and so names no record.
fn file_numeric_id(file: &str) -> Option<i64> {
    let stem = file.strip_suffix(JSONL_SUFFIX)?;
    let digits = &stem[stem.find('-')? + 1..];
    let number: f64 = digits.parse().ok()?;
    safe_integer(Some(&JsonValue::try_from(number).ok()?))
}

/// A byte offset as the JS number `truncateFile` takes.
fn byte_size(size: usize) -> f64 {
    // File sizes stay far below 2^53.
    #[allow(clippy::cast_precision_loss)]
    let size = size as f64;
    size
}

/// UTF-8 decoding of one complete line like `new TextDecoder("utf-8",
/// { fatal: true })`: invalid bytes fail and a leading BOM is dropped.
fn decode_line(bytes: &[u8]) -> Result<&str, std::str::Utf8Error> {
    let text = std::str::from_utf8(bytes)?;
    Ok(text.strip_prefix('\u{FEFF}').unwrap_or(text))
}

async fn read_lines<T>(
    fs: &dyn FileSystem,
    path: &str,
    name: &str,
    cx: &Context,
    mut parse: impl FnMut(&str, usize) -> Result<T, StorageError>,
) -> Result<ParsedFile<T>, StorageError> {
    let bytes = match fs.read_binary_file(path, cx).await {
        Ok(bytes) => bytes,
        Err(error) if error.code == FileErrorCode::NotFound => {
            return Ok(ParsedFile {
                path: path.to_owned(),
                lines: Vec::new(),
            })
        }
        Err(error) => return Err(failed(error_from_file(format!("read of {name}"), error))),
    };
    let last = bytes.iter().rposition(|&byte| byte == b'\n');
    let complete_size = match plan::tail(bytes.len(), last).map_err(failed)? {
        Tail::Whole => bytes.len(),
        Tail::Torn(size) => {
            fs.truncate_file(path, byte_size(size), cx)
                .await
                .map_err(|error| {
                    failed(error_from_file(
                        format!("torn-line truncation of {name}"),
                        error,
                    ))
                })?;
            size
        }
        Tail::Odd => {
            return Err(failed(JsonlPlanError(format!(
                "the open of {name} refused its length and last newline"
            ))))
        }
    };
    let Some(complete) = bytes.get(..complete_size) else {
        return Err(failed(JsonlPlanError(format!(
            "the open of {name} cut it past its end"
        ))));
    };
    let mut lines = Vec::new();
    let mut start = 0;
    let mut line_number = 1;
    for (end, &byte) in complete.iter().enumerate() {
        if byte != b'\n' {
            continue;
        }
        let text = decode_line(&bytes[start..end]).map_err(|error| {
            failed(JsonlCorruptionError::caused(
                format!("Invalid UTF-8 in complete {name} line {line_number}"),
                Arc::new(error),
            ))
        })?;
        lines.push(ParsedLine {
            value: parse(text, line_number)?,
            start,
        });
        start = end + 1;
        line_number += 1;
    }
    Ok(ParsedFile {
        path: path.to_owned(),
        lines,
    })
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
        self.read(move |store| {
            store.find_latest_head_marker(conversation_id, at_or_before_entry_id, cx)
        })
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
            {
                let mut state = self.lock();
                if state.closed {
                    return Ok(());
                }
                state.closed = true;
            }
            self.memory.close(cx).await
        })
    }
}
