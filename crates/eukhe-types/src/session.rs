use std::sync::Arc;

use serde::{Deserialize, Serialize};

use serde_json::Value;

use crate::ai::{
  AssistantMessage, ServiceTier, ToolResultMessage, Usage, UserContent, UserMessage,
};
use crate::JsonMap;

/// Git repository identity captured alongside session headers and `git_state` entries.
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

/// First line of a session file (`type: "session"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionHeader {
  /// Session format version; v1 sessions have no `version` field.
  ///
  /// Field order is the TS `SessionHeader` declaration order
  /// (`type` tag, `version`, `id`, `timestamp`, `cwd`, `parentSession`,
  /// `rlmDepth`, `git`); the serialized line must byte-match the TS
  /// session file's first line, and the JSON map preserves this order
  /// (the workspace's `serde_json` runs with `preserve_order`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub version: Option<u32>,
  /// A single file name: the session's artifact dir joins it under
  /// `session-artifacts/`, so a header id that names another path is a
  /// malformed header.
  #[serde(deserialize_with = "deserialize_session_id")]
  pub id: Arc<str>,
  /// ISO-8601 creation timestamp.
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

/// Whether `id` can name a session on disk: a single file name (the
/// sessions, archive, and `session-artifacts/` dirs join it directly), so
/// not empty, `.` or `..`, and free of `/`, `\`, `:` and NUL.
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

/// `role: "bashExecution"`: a `!`-command execution, rendered as a user turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BashExecutionMessage {
  pub command: String,
  pub output: String,
  /// Exit status; absent while the command is still running.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub exit_code: Option<i64>,
  pub cancelled: bool,
  /// What the output's one bound left out of `output`.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub omitted: Option<crate::output::OmittedOutput>,
  /// Where the complete output is stored.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub artifact: Option<String>,
  /// Unix timestamp in milliseconds.
  pub timestamp: u64,
  /// True excludes this message from LLM context (`!!` prefix).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub exclude_from_context: Option<bool>,
}

/// `role: "custom"`: bookkeeping message with a `customType` tag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomMessage {
  pub custom_type: String,
  pub content: UserContent,
  pub display: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<Value>,
  /// Unix timestamp in milliseconds.
  pub timestamp: u64,
  #[serde(flatten)]
  pub rest: JsonMap,
}

/// `role: "branchSummary"`: summary of a branch the conversation returned from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSummaryMessage {
  pub summary: String,
  pub from_id: String,
  /// Unix timestamp in milliseconds.
  pub timestamp: u64,
}

/// `role: "compactionSummary"`: compaction result presented as a user turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionSummaryMessage {
  pub summary: String,
  pub tokens_before: u64,
  /// Retained messages that precede this summary in transcript presentation.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub retained_message_count: Option<u64>,
  /// User instructions that guided the summary (`/compact <instructions>`).
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub custom_instructions: Option<String>,
  /// Unix timestamp in milliseconds.
  pub timestamp: u64,
}

/// Conversation message stored in `message` entries: the provider-facing
/// messages from [`crate::ai`] plus the coding-agent-only roles.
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
  /// Unix timestamp in milliseconds.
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

/// `type: "thinking_level_change"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThinkingLevelChangeEntry {
  pub thinking_level: String,
}

/// `type: "service_tier_change"`; `serviceTier` may be an explicit null.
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

/// `type: "model_change"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChangeEntry {
  pub provider: String,
  pub model_id: String,
}

/// `type: "compaction"`: compaction performed at this point in the tree.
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

/// `type: "branch_summary"`.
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

/// `type: "custom"`: opaque custom data with a `customType` tag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomEntry {
  pub custom_type: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub data: Option<Value>,
  #[serde(flatten)]
  pub rest: JsonMap,
}

/// Origin of a child-usage attribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChildUsageOrigin {
  SpawnTask,
  AgentMessage,
  DirectUser,
}

/// `type: "child_usage_attributed"`: RLM child usage folded into a parent
/// assistant message, kept separately for audit/UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChildUsageAttributionEntry {
  pub target_id: String,
  pub child_usage: Usage,
  pub aggregate_usage: Usage,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub origin: Option<ChildUsageOrigin>,
}

/// `type: "label"`: a tree-node label set from the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelEntry {
  pub target_id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub label: Option<String>,
}

/// `type: "session_info"`: session display name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfoEntry {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub name: Option<String>,
}

/// `type: "session_state"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionState {
  pub status: SessionStateStatus,
}

/// Lifecycle status of a session file.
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

/// `type: "git_state"`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStateEntry {
  pub git: GitContext,
}

/// `type: "custom_message"`: a custom message preserved verbatim for replay
/// (content/details/display round-trip through session restore).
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

/// One line of a session JSONL file: the header on line one, then tree entries.
///
/// Every entry shares `id`, `parentId` (null at the root), and an ISO-8601
/// `timestamp`; the `type` tag selects the payload.
///
/// Deserialization is catch-all like the TS loader (`JSON.parse` per line):
/// an entry whose `type` is not a known kind - written by a newer build, or a
/// different JSONL file in the sessions tree - is preserved verbatim as
/// [`FileEntry::Unknown`] instead of failing the whole session load. A known
/// kind that fails its own payload validation also degrades to `Unknown`
/// (lossless: the original JSON is kept), so a corrupt line can never block
/// a resume.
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
  /// An entry this version does not model (unknown `type` tag, or a known
  /// tag whose payload failed validation); preserved verbatim.
  Unknown {
    #[serde(flatten)]
    rest: JsonMap,
  },
}

/// Derived internally-tagged deserialization form of [`FileEntry`] over the
/// known entry types; [`FileEntry`] falls back to [`FileEntry::Unknown`] for
/// anything else (see [`FileEntry`] docs).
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
  /// Project a shared field without decoding the rest of an unknown entry.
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

  /// Parent entry id (None for the header / roots with no parent).
  #[must_use]
  pub fn parent_id(&self) -> Option<&str> {
    self.text_field("parentId", |_| None, |base| base.parent_id.as_deref())
  }

  /// ISO-8601 entry timestamp; empty string when absent (older v1 lines).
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

/// Fields shared by every non-header entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryBase {
  pub id: Option<String>,
  /// Parent entry id; null at the root of the session tree.
  #[serde(default)]
  pub parent_id: Option<String>,
  /// ISO-8601 timestamp.
  #[serde(default)]
  pub timestamp: Option<String>,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
