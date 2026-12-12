//! Conversation view mounts (`harness/view.ts`, spec §9.3): one
//! conversation's active transcript and built-in documents, built lazily on
//! the Session line and advanced from the Session's commit publications.

use std::collections::HashMap;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::delta::{apply_immutable, Op, Path, Seg};
use eukhe_chord::json::{to_json, JsonObject, JsonValue};
use eukhe_chord::AttachedReplicatedState;
use futures::future::BoxFuture;

use crate::harness::agent::AGENT_DOC;
use crate::harness::context::{active_entries, capture_context_bounds};
use crate::harness::inbox::INBOX_DOC;
use crate::harness::live::LIVE_DOC;
use crate::harness::mount::{Revision, Views};
use crate::harness::provider::PROVIDER_DOC;
use crate::harness::usage::USAGE_DOC;
use crate::session::{
    CommittedWatch, ObservedValue, OnLineDocument, Ops, Session, SessionError, SessionResult,
};
use crate::types::{
    CommitChange, CommitPublication, ConversationId, ConversationRecord, DocumentCommitChange,
    DocumentId, EntryRecord, Storage,
};

/// Kinds of the mounted built-in documents, in mount order.
const MOUNTED_KINDS: [&str; 5] = ["pi.agent", "pi.live", "pi.inbox", "pi.provider", "pi.usage"];

/// Structural mount of one conversation's active transcript and built-in
/// documents (spec §9.3). Clones share every part; [`ObservedValue::to_json`]
/// is the TS object `{ conversation, entries, docs }`, shared between clones.
#[derive(Clone, Debug)]
pub struct ConversationView {
    conversation: Arc<ConversationRecord>,
    entries: Arc<[Arc<EntryRecord>]>,
    entries_json: JsonValue,
    docs: Arc<JsonObject>,
    json: JsonValue,
}

impl ConversationView {
    fn new(
        conversation: Arc<ConversationRecord>,
        conversation_json: JsonValue,
        entries: Arc<[Arc<EntryRecord>]>,
        entries_json: JsonValue,
        docs: Arc<JsonObject>,
    ) -> Self {
        let mut root = JsonObject::with_capacity(3);
        root.insert("conversation", conversation_json);
        root.insert("entries", entries_json.clone());
        root.insert("docs", JsonValue::Object(Arc::clone(&docs)));
        Self {
            conversation,
            entries,
            entries_json,
            docs,
            json: JsonValue::Object(Arc::new(root)),
        }
    }

    /// The conversation's record.
    #[must_use]
    pub fn conversation(&self) -> &ConversationRecord {
        &self.conversation
    }

    /// Raw active entries, as `ContextView.entries`: the head marker, then the
    /// non-head entries from its head. The records are the published ones,
    /// shared with every event and reader that holds them.
    #[must_use]
    pub fn entries(&self) -> &Arc<[Arc<EntryRecord>]> {
        &self.entries
    }

    /// Built-in conversation documents keyed by kind; absent documents are absent.
    #[must_use]
    pub fn docs(&self) -> &Arc<JsonObject> {
        &self.docs
    }

    /// One built-in document, or `None` when absent.
    #[must_use]
    pub fn doc(&self, kind: &str) -> Option<&JsonValue> {
        self.docs.get(kind)
    }

    /// The view's JSON, `{ conversation, entries, docs }`; clones of one
    /// revision share it.
    #[must_use]
    pub fn to_json_value(&self) -> JsonValue {
        self.json.clone()
    }

    fn conversation_json(&self) -> JsonValue {
        self.json["conversation"].clone()
    }
}

/// Deep equality of the view's JSON (TS `toEqual`).
impl PartialEq for ConversationView {
    fn eq(&self, other: &Self) -> bool {
        self.json == other.json
    }
}

impl ObservedValue for ConversationView {
    fn is_retirement(&self) -> bool {
        false
    }

    fn to_json(&self) -> JsonValue {
        self.json.clone()
    }
}

/// Serialized exact-frame watch of one conversation's view.
pub type ConversationWatch = CommittedWatch<ConversationView>;

/// Mounted incarnation and definition version of one document kind; another
/// incarnation or version is set whole.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Incarnation {
    id: DocumentId,
    version: Option<u64>,
}

pub(super) type ConversationViews = Views<ConversationView>;

impl Revision for ConversationView {
    type Key = ConversationId;
    type Metadata = HashMap<String, Incarnation>;

    async fn build(
        session: &Session,
        storage: &dyn Storage,
        id: ConversationId,
        cx: &Context,
    ) -> SessionResult<(Self, Self::Metadata)> {
        let Some(conversation) = storage.conversation(id, cx).await? else {
            return Err(SessionError::error(format!(
                "Conversation {id} does not exist"
            )));
        };
        let bounds = capture_context_bounds(storage, id, cx, None).await?;
        let entries = active_entries(storage, id, bounds.as_ref(), cx).await?;
        let loaded: [(&str, Option<OnLineDocument>); 5] = [
            (
                "pi.agent",
                session
                    .conversation_document_on_line(&AGENT_DOC, id, cx)
                    .await?,
            ),
            (
                "pi.live",
                session
                    .conversation_document_on_line(&LIVE_DOC, id, cx)
                    .await?,
            ),
            (
                "pi.inbox",
                session
                    .conversation_document_on_line(&INBOX_DOC, id, cx)
                    .await?,
            ),
            (
                "pi.provider",
                session
                    .conversation_document_on_line(&PROVIDER_DOC, id, cx)
                    .await?,
            ),
            (
                "pi.usage",
                session
                    .conversation_document_on_line(&USAGE_DOC, id, cx)
                    .await?,
            ),
        ];
        let mut docs = JsonObject::new();
        let mut incarnations = HashMap::new();
        for (kind, document) in loaded {
            let Some(document) = document else {
                continue;
            };
            docs.insert(kind, JsonValue::Object(document.value));
            incarnations.insert(
                kind.to_owned(),
                Incarnation {
                    id: document.record.id,
                    version: Some(document.version),
                },
            );
        }
        let conversation_json = to_json(&conversation)?;
        let entries_json = JsonValue::Array(Arc::new(
            entries
                .iter()
                .map(|entry| entry_json(entry))
                .collect::<Vec<_>>(),
        ));
        Ok((
            ConversationView::new(
                Arc::new(conversation),
                conversation_json,
                entries.into(),
                entries_json,
                Arc::new(docs),
            ),
            incarnations,
        ))
    }

    fn reduce(
        &self,
        id: ConversationId,
        incarnations: &mut Self::Metadata,
        publication: &CommitPublication,
    ) -> Option<(Self, Ops)> {
        let mut doc_ops: Vec<Op> = Vec::new();
        let mut entry_ops: Vec<Op> = Vec::new();
        let mut entries: Option<(Vec<Arc<EntryRecord>>, Vec<JsonValue>)> = None;
        // Entry writes are published in ID order.
        for change in &publication.changes {
            match change {
                CommitChange::Entry(entry) if entry.conversation_id == id => {
                    let (list, json) = entries.get_or_insert_with(|| {
                        (
                            self.entries.to_vec(),
                            self.entries_json.as_array().unwrap_or_default().to_vec(),
                        )
                    });
                    let value = entry_json(entry);
                    let Some(target) = entry.head else {
                        entry_ops.push(Op::Splice(
                            vec![Seg::from("entries")],
                            list.len(),
                            0,
                            vec![value.clone()],
                        ));
                        list.push(Arc::clone(entry));
                        json.push(value);
                        continue;
                    };
                    // A head marker keeps the non-head entries from its head,
                    // which are always a suffix, and goes in front.
                    let kept = list
                        .iter()
                        .position(|candidate| candidate.head.is_none() && candidate.id >= target)
                        .unwrap_or(list.len());
                    entry_ops.push(Op::Splice(
                        vec![Seg::from("entries")],
                        0,
                        kept,
                        vec![value.clone()],
                    ));
                    list.splice(0..kept, [Arc::clone(entry)]);
                    json.splice(0..kept, [value]);
                }
                CommitChange::Document(DocumentCommitChange::Document {
                    record,
                    conversation_id,
                    version,
                    value,
                    ops,
                }) if *conversation_id == Some(id) => {
                    let kind = record.kind.as_str();
                    if !MOUNTED_KINDS.contains(&kind) || record.key.is_some() {
                        continue;
                    }
                    let path: Path = vec![Seg::from("docs"), Seg::from(kind)];
                    let mounted_incarnation = incarnations.get(kind).copied();
                    match value {
                        None => {
                            if mounted_incarnation.map(|mounted| mounted.id) != Some(record.id) {
                                continue;
                            }
                            incarnations.remove(kind);
                            doc_ops.push(Op::Delete(path));
                        }
                        Some(value) => {
                            let incarnation = Incarnation {
                                id: record.id,
                                version: *version,
                            };
                            if mounted_incarnation == Some(incarnation) {
                                doc_ops.extend(ops.iter().map(|op| prefixed(op, &path)));
                            } else {
                                incarnations.insert(kind.to_owned(), incarnation);
                                doc_ops.push(Op::Set(path, JsonValue::Object(Arc::clone(value))));
                            }
                        }
                    }
                }
                CommitChange::Entry(_)
                | CommitChange::Document(_)
                | CommitChange::Conversation(_)
                | CommitChange::Task(_)
                | CommitChange::Submission(_) => {}
            }
        }
        if doc_ops.is_empty() && entry_ops.is_empty() {
            // Event observers still receive publications that leave the view unchanged.
            return Some((self.clone(), Ops::from(doc_ops)));
        }
        let docs = if doc_ops.is_empty() {
            Arc::clone(&self.docs)
        } else {
            apply_docs(&self.docs, &doc_ops)
        };
        doc_ops.extend(entry_ops);

        let (entries, entries_json) = match entries {
            Some((list, json)) => (Arc::from(list), JsonValue::Array(Arc::new(json))),
            None => (Arc::clone(&self.entries), self.entries_json.clone()),
        };
        let next = ConversationView::new(
            Arc::clone(&self.conversation),
            self.conversation_json(),
            entries,
            entries_json,
            docs,
        );
        Some((next, Ops::from(doc_ops)))
    }
}

/// The JSON of a committed entry record.
fn entry_json(entry: &EntryRecord) -> JsonValue {
    // Committed entry records were validated as JSON when they were written.
    to_json(entry).expect("committed entry records are JSON")
}

/// Apply document operations under `docs` to the mounted documents.
fn apply_docs(docs: &Arc<JsonObject>, ops: &[Op]) -> Arc<JsonObject> {
    let mut root = JsonObject::with_capacity(1);
    root.insert("docs", JsonValue::Object(Arc::clone(docs)));
    // Committed document operations apply to the committed revision the mount holds.
    let next = apply_immutable(&JsonValue::Object(Arc::new(root)), ops)
        .expect("committed document operations apply to the mounted documents");
    match &next["docs"] {
        JsonValue::Object(docs) => Arc::clone(docs),
        JsonValue::Null
        | JsonValue::Bool(_)
        | JsonValue::Number(_)
        | JsonValue::String(_)
        | JsonValue::Array(_) => {
            unreachable!("operations under `docs/<kind>` keep `docs` an object")
        }
    }
}

/// `op` moved under `prefix`; a root replacement becomes a set of the prefix.
pub(crate) fn prefixed(op: &Op, prefix: &[Seg]) -> Op {
    let at = |path: &Path| -> Path { prefix.iter().chain(path).cloned().collect() };
    match op {
        Op::Replace(value) => Op::Set(prefix.to_vec(), value.clone()),
        Op::Splice(path, start, deleted, items) => {
            Op::Splice(at(path), *start, *deleted, items.clone())
        }
        Op::Move(path, order) => Op::Move(at(path), order.clone()),
        Op::Set(path, value) => Op::Set(at(path), value.clone()),
        Op::Delete(path) => Op::Delete(at(path)),
        Op::Append(path, text) => Op::Append(at(path), text.clone()),
        Op::Truncate(path, count) => Op::Truncate(at(path), *count),
    }
}

impl crate::harness::Conversation {
    /// A disposable read-only Chord state of this conversation's view.
    #[must_use = "the state is attached only when the future runs"]
    pub fn view_state(
        &self,
        cx: &Context,
    ) -> BoxFuture<'static, SessionResult<AttachedReplicatedState>> {
        self.core().views().state(self.id(), cx)
    }

    /// A serialized exact-frame watch of this conversation's view; cancelling
    /// `cx` stops it.
    #[must_use = "the watch is attached only when the future runs"]
    pub fn watch(&self, cx: &Context) -> BoxFuture<'static, SessionResult<ConversationWatch>> {
        self.core().views().watch(self.id(), cx)
    }
}
