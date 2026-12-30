use std::sync::Arc;

use serde::{Deserialize, Serialize};

use serde_json::Value;

use crate::ai::{
  AssistantMessage, ServiceTier, ToolResultMessage, Usage, UserContent, UserMessage,
};
use crate::JsonMap;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitContext {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub repo_url: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub commit: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionHeader {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub version: Option<u32>,
  #[serde(deserialize_with = "deserialize_session_id")]
  pub id: Arc<str>,
  pub timestamp: String,
  pub cwd: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub parent_session: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub rlm_depth: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub git: Option<GitContext>,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[must_use]
pub fn is_valid_session_id(id: &str) -> bool {
  !matches!(id, "" | "." | "..") && !id.contains(['/', '\\', ':', '\0'])
}

fn deserialize_session_id<'de, D: serde::Deserializer<'de>>(
  deserializer: D,
) -> Result<Arc<str>, D::Error> {
  let id = String::deserialize(deserializer)?;
  if !is_valid_session_id(&id) {
    return Err(serde::de::Error::invalid_value(
      serde::de::Unexpected::Str(&id),
      &"a session id that is a single file name",
    ));
  }
  Ok(Arc::from(id))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BashExecutionMessage {
  pub command: String,
  pub output: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub exit_code: Option<i64>,
  pub cancelled: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub omitted: Option<crate::output::OmittedOutput>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub artifact: Option<String>,
  pub timestamp: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub exclude_from_context: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomMessage {
  pub custom_type: String,
  pub content: UserContent,
  pub display: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<Value>,
  pub timestamp: u64,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSummaryMessage {
  pub summary: String,
  pub from_id: String,
  pub timestamp: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionSummaryMessage {
  pub summary: String,
  pub tokens_before: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub retained_message_count: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub custom_instructions: Option<String>,
  pub timestamp: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "camelCase")]
pub enum AgentMessage {
  User(UserMessage),
  Assistant(AssistantMessage),
  ToolResult(ToolResultMessage),
  BashExecution(BashExecutionMessage),
  Custom(CustomMessage),
  BranchSummary(BranchSummaryMessage),
  CompactionSummary(CompactionSummaryMessage),
}

impl AgentMessage {
  #[must_use]
  pub fn timestamp(&self) -> u64 {
    match self {
      Self::User(message) => message.timestamp,
      Self::Assistant(message) => message.timestamp,
      Self::ToolResult(message) => message.timestamp,
      Self::BashExecution(message) => message.timestamp,
      Self::Custom(message) => message.timestamp,
      Self::BranchSummary(message) => message.timestamp,
      Self::CompactionSummary(message) => message.timestamp,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThinkingLevelChangeEntry {
  pub thinking_level: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceTierChangeEntry {
  #[serde(default, deserialize_with = "deserialize_nullable_service_tier")]
  pub service_tier: Option<ServiceTier>,
}

fn deserialize_nullable_service_tier<'de, D: serde::Deserializer<'de>>(
  deserializer: D,
) -> Result<Option<ServiceTier>, D::Error> {
  let value: Option<ServiceTier> = Option::deserialize(deserializer)?;
  Ok(value)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChangeEntry {
  pub provider: String,
  pub model_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionEntry {
  pub summary: String,
  pub first_kept_entry_id: String,
  pub tokens_before: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<Value>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub from_hook: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub custom_instructions: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub usage: Option<Usage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSummaryEntry {
  pub from_id: String,
  pub summary: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<Value>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub from_hook: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub usage: Option<Usage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomEntry {
  pub custom_type: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub data: Option<Value>,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChildUsageOrigin {
  SpawnTask,
  AgentMessage,
  DirectUser,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildUsageAttributionEntry {
  pub target_id: String,
  pub child_usage: Usage,
  pub aggregate_usage: Usage,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub origin: Option<ChildUsageOrigin>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelEntry {
  pub target_id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfoEntry {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionState {
  pub status: SessionStateStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionStateStatus {
  Active,
  Archived,
  Crash,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStateEntry {
  pub state: SessionState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStateEntry {
  pub git: GitContext,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomMessageEntry {
  pub custom_type: String,
  pub content: UserContent,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<Value>,
  pub display: bool,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
  tag = "type",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
pub enum FileEntry {
  #[serde(rename = "session")]
  Header {
    #[serde(flatten)]
    header: SessionHeader,
  },
  Message {
    message: AgentMessage,
    #[serde(flatten)]
    base: EntryBase,
  },
  ThinkingLevelChange {
    #[serde(flatten)]
    payload: ThinkingLevelChangeEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  ServiceTierChange {
    #[serde(flatten)]
    payload: ServiceTierChangeEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  ModelChange {
    #[serde(flatten)]
    payload: ModelChangeEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  Compaction {
    #[serde(flatten)]
    payload: CompactionEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  BranchSummary {
    #[serde(flatten)]
    payload: BranchSummaryEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  Custom {
    #[serde(flatten)]
    payload: CustomEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  ChildUsageAttributed {
    #[serde(flatten)]
    payload: ChildUsageAttributionEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  Label {
    #[serde(flatten)]
    payload: LabelEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  SessionInfo {
    #[serde(flatten)]
    payload: SessionInfoEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  SessionState {
    #[serde(flatten)]
    payload: SessionStateEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  GitState {
    #[serde(flatten)]
    payload: GitStateEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  CustomMessage {
    #[serde(flatten)]
    payload: CustomMessageEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  Unknown {
    #[serde(flatten)]
    rest: JsonMap,
  },
}

#[derive(Deserialize)]
#[serde(
  remote = "FileEntry",
  tag = "type",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
enum KnownFileEntry {
  #[serde(rename = "session")]
  Header {
    #[serde(flatten)]
    header: SessionHeader,
  },
  Message {
    message: AgentMessage,
    #[serde(flatten)]
    base: EntryBase,
  },
  ThinkingLevelChange {
    #[serde(flatten)]
    payload: ThinkingLevelChangeEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  ServiceTierChange {
    #[serde(flatten)]
    payload: ServiceTierChangeEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  ModelChange {
    #[serde(flatten)]
    payload: ModelChangeEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  Compaction {
    #[serde(flatten)]
    payload: CompactionEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  BranchSummary {
    #[serde(flatten)]
    payload: BranchSummaryEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  Custom {
    #[serde(flatten)]
    payload: CustomEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  ChildUsageAttributed {
    #[serde(flatten)]
    payload: ChildUsageAttributionEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  Label {
    #[serde(flatten)]
    payload: LabelEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  SessionInfo {
    #[serde(flatten)]
    payload: SessionInfoEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  SessionState {
    #[serde(flatten)]
    payload: SessionStateEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  GitState {
    #[serde(flatten)]
    payload: GitStateEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
  CustomMessage {
    #[serde(flatten)]
    payload: CustomMessageEntry,
    #[serde(flatten)]
    base: EntryBase,
  },
}

impl<'de> Deserialize<'de> for FileEntry {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let value = Value::deserialize(deserializer)?;
    // Known kinds parse through the tagged mirror; anything else degrades
    // to the verbatim `Unknown` entry instead of failing the load.
    if let Ok(entry) = KnownFileEntry::deserialize(&value) {
      Ok(entry)
    } else {
      match value {
        Value::Object(rest) => Ok(FileEntry::Unknown { rest }),
        other => Err(<D::Error as serde::de::Error>::custom(format!(
          "session entry must be a JSON object, got {other}"
        ))),
      }
    }
  }
}

impl FileEntry {
  fn text_field<'a>(
    &'a self,
    key: &str,
    header_field: impl FnOnce(&'a SessionHeader) -> Option<&'a str>,
    base_field: impl FnOnce(&'a EntryBase) -> Option<&'a str>,
  ) -> Option<&'a str> {
    match self {
      FileEntry::Header { header } => header_field(header),
      FileEntry::Unknown { rest } => rest.get(key).and_then(Value::as_str),
      FileEntry::Message { base, .. }
      | FileEntry::ThinkingLevelChange { base, .. }
      | FileEntry::ServiceTierChange { base, .. }
      | FileEntry::ModelChange { base, .. }
      | FileEntry::Compaction { base, .. }
      | FileEntry::BranchSummary { base, .. }
      | FileEntry::Custom { base, .. }
      | FileEntry::ChildUsageAttributed { base, .. }
      | FileEntry::Label { base, .. }
      | FileEntry::SessionInfo { base, .. }
      | FileEntry::SessionState { base, .. }
      | FileEntry::GitState { base, .. }
      | FileEntry::CustomMessage { base, .. } => base_field(base),
    }
  }

  #[must_use]
  pub fn id(&self) -> Option<&str> {
    self.text_field("id", |header| Some(&header.id), |base| base.id.as_deref())
  }

  #[must_use]
  pub fn parent_id(&self) -> Option<&str> {
    self.text_field("parentId", |_| None, |base| base.parent_id.as_deref())
  }

  #[must_use]
  pub fn timestamp(&self) -> &str {
    self
      .text_field(
        "timestamp",
        |header| Some(&header.timestamp),
        |base| base.timestamp.as_deref(),
      )
      .unwrap_or_default()
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryBase {
  pub id: Option<String>,
  #[serde(default)]
  pub parent_id: Option<String>,
  #[serde(default)]
  pub timestamp: Option<String>,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
