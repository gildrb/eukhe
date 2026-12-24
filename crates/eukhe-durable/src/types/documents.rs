use std::fmt;
use std::sync::Arc;

use eukhe_chord::delta::Op;
use eukhe_chord::json::{JsonObject, JsonValue};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::ids::{ConversationId, DocumentId, Seq, TaskId};
use super::json_serde::{forbidden, into_object, object, required, ObjectRef};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DocumentHistory {
  Latest,
  Rewindable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DocumentFork {
  AsOf,
  Current,
  Initial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LatestFork {
  Current,
  Initial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RewindableFork {
  AsOf,
  Current,
  Initial,
}

impl From<LatestFork> for DocumentFork {
  fn from(fork: LatestFork) -> Self {
    match fork {
      LatestFork::Current => Self::Current,
      LatestFork::Initial => Self::Initial,
    }
  }
}

impl From<RewindableFork> for DocumentFork {
  fn from(fork: RewindableFork) -> Self {
    match fork {
      RewindableFork::AsOf => Self::AsOf,
      RewindableFork::Current => Self::Current,
      RewindableFork::Initial => Self::Initial,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConversationSemantics {
  Latest(LatestFork),
  Rewindable(RewindableFork),
}

impl ConversationSemantics {
  #[must_use]
  pub fn history(self) -> DocumentHistory {
    match self {
      Self::Latest(_) => DocumentHistory::Latest,
      Self::Rewindable(_) => DocumentHistory::Rewindable,
    }
  }

  #[must_use]
  pub fn fork(self) -> DocumentFork {
    match self {
      Self::Latest(fork) => fork.into(),
      Self::Rewindable(fork) => fork.into(),
    }
  }

  #[must_use]
  pub fn from_parts(history: DocumentHistory, fork: DocumentFork) -> Option<Self> {
    Some(match (history, fork) {
      (DocumentHistory::Latest, DocumentFork::AsOf) => return None,
      (DocumentHistory::Latest, DocumentFork::Current) => Self::Latest(LatestFork::Current),
      (DocumentHistory::Latest, DocumentFork::Initial) => Self::Latest(LatestFork::Initial),
      (DocumentHistory::Rewindable, DocumentFork::AsOf) => Self::Rewindable(RewindableFork::AsOf),
      (DocumentHistory::Rewindable, DocumentFork::Current) => {
        Self::Rewindable(RewindableFork::Current)
      }
      (DocumentHistory::Rewindable, DocumentFork::Initial) => {
        Self::Rewindable(RewindableFork::Initial)
      }
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocumentSemantics {
  Session,
  Conversation(ConversationSemantics),
  Task,
}

impl DocumentSemantics {
  #[must_use]
  pub fn scope_name(self) -> &'static str {
    match self {
      Self::Session => "session",
      Self::Conversation(_) => "conversation",
      Self::Task => "task",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointInfo {
  pub deltas_since_base: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum DocumentScope {
  Session,
  Conversation { conversation_id: ConversationId },
  Task { task_id: TaskId },
}

impl DocumentScope {
  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::Session => "session",
      Self::Conversation { .. } => "conversation",
      Self::Task { .. } => "task",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocumentRecordScope {
  Session,
  Conversation {
    conversation_id: ConversationId,
    semantics: ConversationSemantics,
  },
  Task {
    task_id: TaskId,
  },
}

impl DocumentRecordScope {
  #[must_use]
  pub fn scope(self) -> DocumentScope {
    match self {
      Self::Session => DocumentScope::Session,
      Self::Conversation {
        conversation_id, ..
      } => DocumentScope::Conversation { conversation_id },
      Self::Task { task_id } => DocumentScope::Task { task_id },
    }
  }

  #[must_use]
  pub fn semantics(self) -> DocumentSemantics {
    match self {
      Self::Session => DocumentSemantics::Session,
      Self::Conversation { semantics, .. } => DocumentSemantics::Conversation(semantics),
      Self::Task { .. } => DocumentSemantics::Task,
    }
  }

  fn conversation_semantics(self) -> Option<ConversationSemantics> {
    match self {
      Self::Conversation { semantics, .. } => Some(semantics),
      Self::Session | Self::Task { .. } => None,
    }
  }

  #[must_use]
  pub fn history(self) -> Option<DocumentHistory> {
    self
      .conversation_semantics()
      .map(ConversationSemantics::history)
  }

  #[must_use]
  pub fn fork(self) -> Option<DocumentFork> {
    self
      .conversation_semantics()
      .map(ConversationSemantics::fork)
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentCreate {
  pub id: DocumentId,
  pub kind: String,
  pub key: Option<String>,
  pub scope: DocumentRecordScope,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentRecord {
  pub id: DocumentId,
  pub kind: String,
  pub key: Option<String>,
  pub scope: DocumentRecordScope,
  pub created_at: Seq,
  pub retired_at: Option<Seq>,
}

impl DocumentRecord {
  #[must_use]
  pub fn from_create(create: DocumentCreate, created_at: Seq) -> Self {
    Self {
      id: create.id,
      kind: create.kind,
      key: create.key,
      scope: create.scope,
      created_at,
      retired_at: None,
    }
  }
}

pub trait DocumentIdentity {
  fn id(&self) -> DocumentId;
  fn kind(&self) -> &str;
  fn key(&self) -> Option<&str>;
  fn record_scope(&self) -> DocumentRecordScope;
}

impl DocumentIdentity for DocumentCreate {
  fn id(&self) -> DocumentId {
    self.id
  }

  fn kind(&self) -> &str {
    &self.kind
  }

  fn key(&self) -> Option<&str> {
    self.key.as_deref()
  }

  fn record_scope(&self) -> DocumentRecordScope {
    self.scope
  }
}

impl DocumentIdentity for DocumentRecord {
  fn id(&self) -> DocumentId {
    self.id
  }

  fn kind(&self) -> &str {
    &self.kind
  }

  fn key(&self) -> Option<&str> {
    self.key.as_deref()
  }

  fn record_scope(&self) -> DocumentRecordScope {
    self.scope
  }
}

fn serialize_document<S: Serializer>(
  serializer: S,
  name: &'static str,
  identity: &impl DocumentIdentity,
  lifetime: Option<(Seq, Option<Seq>)>,
) -> Result<S::Ok, S::Error> {
  let scope = identity.record_scope();
  let mut out = serializer.serialize_struct(name, 8)?;
  out.serialize_field("id", &identity.id())?;
  out.serialize_field("kind", identity.kind())?;
  if let Some(key) = identity.key() {
    out.serialize_field("key", key)?;
  }
  out.serialize_field("scope", &scope.scope())?;
  if let DocumentRecordScope::Conversation { semantics, .. } = scope {
    out.serialize_field("history", &semantics.history())?;
    out.serialize_field("fork", &semantics.fork())?;
  }
  if let Some((created_at, retired_at)) = lifetime {
    out.serialize_field("createdAt", &created_at)?;
    if let Some(retired_at) = retired_at {
      out.serialize_field("retiredAt", &retired_at)?;
    }
  }
  out.end()
}

impl Serialize for DocumentCreate {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serialize_document(serializer, "DocumentCreate", self, None)
  }
}

impl Serialize for DocumentRecord {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serialize_document(
      serializer,
      "DocumentRecord",
      self,
      Some((self.created_at, self.retired_at)),
    )
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocumentWire {
  id: DocumentId,
  kind: String,
  #[serde(default)]
  key: Option<String>,
  scope: DocumentScope,
  #[serde(default)]
  history: Option<DocumentHistory>,
  #[serde(default)]
  fork: Option<DocumentFork>,
  #[serde(default)]
  created_at: Option<Seq>,
  #[serde(default)]
  retired_at: Option<Seq>,
}

impl DocumentWire {
  fn record_scope<E: serde::de::Error>(&self) -> Result<DocumentRecordScope, E> {
    match self.scope {
      DocumentScope::Session => {
        forbidden(self.history.as_ref(), "history", "a session document")?;
        forbidden(self.fork.as_ref(), "fork", "a session document")?;
        Ok(DocumentRecordScope::Session)
      }
      DocumentScope::Task { task_id } => {
        forbidden(self.history.as_ref(), "history", "a task document")?;
        forbidden(self.fork.as_ref(), "fork", "a task document")?;
        Ok(DocumentRecordScope::Task { task_id })
      }
      DocumentScope::Conversation { conversation_id } => {
        let history = required(self.history, "history", "a conversation document")?;
        let fork = required(self.fork, "fork", "a conversation document")?;
        let semantics = ConversationSemantics::from_parts(history, fork)
          .ok_or_else(|| E::custom("a latest conversation document cannot fork asOf"))?;
        Ok(DocumentRecordScope::Conversation {
          conversation_id,
          semantics,
        })
      }
    }
  }
}

impl<'de> Deserialize<'de> for DocumentCreate {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let wire = DocumentWire::deserialize(deserializer)?;
    forbidden(
      wire.created_at.as_ref(),
      "createdAt",
      "a document create value",
    )?;
    forbidden(
      wire.retired_at.as_ref(),
      "retiredAt",
      "a document create value",
    )?;
    let scope = wire.record_scope()?;
    Ok(Self {
      id: wire.id,
      kind: wire.kind,
      key: wire.key,
      scope,
    })
  }
}

impl<'de> Deserialize<'de> for DocumentRecord {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let wire = DocumentWire::deserialize(deserializer)?;
    let scope = wire.record_scope()?;
    let created_at = required(wire.created_at, "createdAt", "a document record")?;
    Ok(Self {
      id: wire.id,
      kind: wire.kind,
      key: wire.key,
      scope,
      created_at,
      retired_at: wire.retired_at,
    })
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocumentPoint {
  Current,
  At(Seq),
}

impl Serialize for DocumentPoint {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    match self {
      Self::Current => serializer.serialize_str("current"),
      Self::At(seq) => seq.serialize(serializer),
    }
  }
}

impl<'de> Deserialize<'de> for DocumentPoint {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    match JsonValue::deserialize(deserializer)? {
      JsonValue::String(text) if &*text == "current" => Ok(Self::Current),
      JsonValue::Number(number) => number
        .as_u64()
        .map(|value| Self::At(Seq::from_number(value)))
        .ok_or_else(|| serde::de::Error::custom(format!("invalid document point {number}"))),
      other => Err(serde::de::Error::custom(format!(
        "invalid document point {other}"
      ))),
    }
  }
}

impl fmt::Display for DocumentPoint {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Current => f.write_str("current"),
      Self::At(seq) => fmt::Display::fmt(seq, f),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DocumentAddress {
  pub kind: String,
  pub scope: DocumentScope,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub key: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentBase {
  pub version: u64,
  pub value: Arc<JsonObject>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentDelta {
  pub version: u64,
  pub ops: Arc<[Op]>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DocumentContent {
  Base(DocumentBase),
  Delta(DocumentDelta),
}

impl DocumentContent {
  #[must_use]
  pub fn version(&self) -> u64 {
    match self {
      Self::Base(base) => base.version,
      Self::Delta(delta) => delta.version,
    }
  }
}

fn serialize_content<S, V>(
  serializer: S,
  version: u64,
  kind: &str,
  field: &'static str,
  value: &V,
) -> Result<S::Ok, S::Error>
where
  S: Serializer,
  V: Serialize + ?Sized,
{
  let mut out = serializer.serialize_struct("DocumentContent", 3)?;
  out.serialize_field("version", &version)?;
  out.serialize_field("kind", kind)?;
  out.serialize_field(field, value)?;
  out.end()
}

impl Serialize for DocumentBase {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    serialize_content(
      serializer,
      self.version,
      "base",
      "value",
      &ObjectRef(&self.value),
    )
  }
}

impl Serialize for DocumentContent {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    match self {
      Self::Base(base) => base.serialize(serializer),
      Self::Delta(delta) => {
        serialize_content(serializer, delta.version, "delta", "ops", &*delta.ops)
      }
    }
  }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum ContentKind {
  Base,
  Delta,
}

#[derive(Deserialize)]
struct ContentWire {
  version: u64,
  kind: ContentKind,
  #[serde(default)]
  value: Option<JsonValue>,
  #[serde(default)]
  ops: Option<Vec<Op>>,
}

impl ContentWire {
  fn content<E: serde::de::Error>(self) -> Result<DocumentContent, E> {
    match self.kind {
      ContentKind::Base => {
        forbidden(self.ops.as_ref(), "ops", "a document base")?;
        let value = into_object(required(self.value, "value", "a document base")?)?;
        Ok(DocumentContent::Base(DocumentBase {
          version: self.version,
          value,
        }))
      }
      ContentKind::Delta => {
        forbidden(self.value.as_ref(), "value", "a document delta")?;
        let ops = required(self.ops, "ops", "a document delta")?;
        Ok(DocumentContent::Delta(DocumentDelta {
          version: self.version,
          ops: Arc::from(ops),
        }))
      }
    }
  }
}

impl<'de> Deserialize<'de> for DocumentContent {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    ContentWire::deserialize(deserializer)?.content()
  }
}

impl<'de> Deserialize<'de> for DocumentBase {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    match ContentWire::deserialize(deserializer)?.content()? {
      DocumentContent::Base(base) => Ok(base),
      DocumentContent::Delta(_) => Err(serde::de::Error::custom(
        "document creation always starts from a complete base",
      )),
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DocumentCopySource {
  pub id: DocumentId,
  pub at: DocumentPoint,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredDocument {
  pub record: DocumentRecord,
  pub version: u64,
  #[serde(with = "object")]
  pub value: Arc<JsonObject>,
  pub deltas_since_base: u64,
}
