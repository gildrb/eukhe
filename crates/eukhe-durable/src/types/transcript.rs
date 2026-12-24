use std::ops::Deref;

use eukhe_chord::json::{from_json, to_json, JsonError, JsonValue};
use eukhe_types::pi_ai::Message;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::ids::{ConversationId, EntryId, TaskId};
use super::json_serde::present;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum ConversationOwnership {
  Ownerless,
  Task { task_id: TaskId },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationParent {
  pub conversation_id: ConversationId,
  pub at: EntryId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationOwner {
  pub conversation_id: ConversationId,
  pub task_id: TaskId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationRecord {
  pub id: ConversationId,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub parent: Option<ConversationParent>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub owner: Option<ConversationOwner>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextEdit {
  pub target: EntryId,
  #[serde(flatten)]
  pub action: ContextEditAction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum ContextEditAction {
  Omit,
  Replace { messages: Vec<Message> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryRecord {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub model: Option<Vec<Message>>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    deserialize_with = "present"
  )]
  pub data: Option<JsonValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub edits: Option<Vec<ContextEdit>>,
  pub kind: String,
  pub id: EntryId,
  pub conversation_id: ConversationId,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub head: Option<EntryId>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub by_task_id: Option<TaskId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryHead {
  Entry(EntryId),
  SelfEntry,
}

impl Serialize for EntryHead {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    match self {
      Self::Entry(id) => id.serialize(serializer),
      Self::SelfEntry => serializer.serialize_str("self"),
    }
  }
}

impl<'de> Deserialize<'de> for EntryHead {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    match JsonValue::deserialize(deserializer)? {
      JsonValue::String(text) if &*text == "self" => Ok(Self::SelfEntry),
      JsonValue::Number(number) => number
        .as_u64()
        .map(|value| Self::Entry(EntryId::from_number(value)))
        .ok_or_else(|| serde::de::Error::custom(format!("invalid entry head {number}"))),
      other => Err(serde::de::Error::custom(format!(
        "invalid entry head {other}"
      ))),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryDraft {
  pub kind: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub model: Option<Vec<Message>>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    deserialize_with = "present"
  )]
  pub data: Option<JsonValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub head: Option<EntryHead>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub edits: Option<Vec<ContextEdit>>,
}

impl EntryDraft {
  #[must_use]
  pub fn new(kind: impl Into<String>) -> Self {
    Self {
      kind: kind.into(),
      model: None,
      data: None,
      head: None,
      edits: None,
    }
  }
}

pub trait EntryData: Sized {
  /// # Errors
  fn decode(data: Option<&JsonValue>) -> Result<Self, JsonError>;

  /// # Errors
  fn encode(&self) -> Result<Option<JsonValue>, JsonError>;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoData;

impl EntryData for NoData {
  fn decode(_data: Option<&JsonValue>) -> Result<Self, JsonError> {
    Ok(Self)
  }

  fn encode(&self) -> Result<Option<JsonValue>, JsonError> {
    Ok(None)
  }
}

impl<T: Serialize + DeserializeOwned> EntryData for T {
  fn decode(data: Option<&JsonValue>) -> Result<Self, JsonError> {
    from_json(data.unwrap_or(&JsonValue::Null))
  }

  fn encode(&self) -> Result<Option<JsonValue>, JsonError> {
    to_json(self).map(Some)
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypedEntry<D> {
  entry: EntryRecord,
  data: D,
}

impl<D> TypedEntry<D> {
  #[must_use]
  pub fn new(entry: EntryRecord, data: D) -> Self {
    Self { entry, data }
  }

  #[must_use]
  pub fn data(&self) -> &D {
    &self.data
  }

  #[must_use]
  pub fn entry(&self) -> &EntryRecord {
    &self.entry
  }

  #[must_use]
  pub fn into_entry(self) -> EntryRecord {
    self.entry
  }
}

impl<D> Deref for TypedEntry<D> {
  type Target = EntryRecord;

  fn deref(&self) -> &EntryRecord {
    &self.entry
  }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TypedEntryDraft<D> {
  pub model: Option<Vec<Message>>,
  pub data: D,
  pub head: Option<EntryHead>,
  pub edits: Option<Vec<ContextEdit>>,
}
