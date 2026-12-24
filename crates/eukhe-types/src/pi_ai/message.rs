use std::sync::Arc;

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize};

use super::content::{
  null_as_default, AssistantContentBlock, SystemContent, ToolCall, UserContent, UserContentBlock,
};
use super::settings::ModelThinkingLevel;
use super::string_enum::{open_string_enum, string_enum};
use super::timing::ResponseTiming;
use super::tool::{Tool, ToolReference};
use super::usage::{StopReason, Usage};
use super::{Api, JsonObject, JsonValue, ProviderId};

pub(crate) fn present_json<'de, D: Deserializer<'de>>(
  deserializer: D,
) -> Result<Option<JsonValue>, D::Error> {
  JsonValue::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeferredHandle {
  pub provider: String,
  pub model_id: String,
  pub api: String,
  pub id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub expires_at: Option<u64>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "super::js_number::option::serialize"
  )]
  pub poll_after_ms: Option<f64>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    deserialize_with = "present_json"
  )]
  pub data: Option<JsonValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DiagnosticCode {
  String(String),
  Number(#[serde(serialize_with = "super::js_number::serialize")] f64),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DiagnosticErrorInfo {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub name: Option<String>,
  pub message: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub stack: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub code: Option<DiagnosticCode>,
}

open_string_enum! {
    pub enum DiagnosticKind {
        Retry => "retry",
        ProviderStreamFailure => "provider_stream_failure",
        ProviderQuotaPark => "provider_quota_park",
        ProviderQuotaResume => "provider_quota_resume",
        ProviderTransportFailure => "provider_transport_failure",
        AnthropicInputTransformations => "anthropic_input_transformations",
        OidcFederation => "oidc_federation",
        BedrockResponseFailure => "bedrock_response_failure",
        PiMessagesRewrite => "pi_messages_rewrite",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssistantMessageDiagnostic {
  #[serde(rename = "type")]
  pub kind: DiagnosticKind,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub error: Option<DiagnosticErrorInfo>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<JsonObject>,
}

string_enum! {
    pub enum StreamFailureKind {
        Refusal => "refusal",
        Safety => "safety",
        PaymentRequired => "payment_required",
        Overloaded => "overloaded",
        RateLimit => "rate_limit",
        ServerError => "server_error",
        Auth => "auth",
        Permission => "permission",
        InvalidRequest => "invalid_request",
        MalformedResponse => "malformed_response",
        StreamDrop => "stream_drop",
        StreamStalled => "stream_stalled",
        StreamRepeating => "stream_repeating",
        Unknown => "unknown",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename = "system", rename_all = "camelCase")]
pub struct SystemMessage {
  pub content: SystemContent,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub sections: Option<IndexMap<String, Option<String>>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tools_removed: Option<Vec<ToolReference>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tools_added: Option<Vec<Tool>>,
  pub timestamp: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "role", rename = "user")]
pub struct UserMessage {
  #[serde(default, deserialize_with = "null_as_default")]
  pub content: UserContent,
  pub timestamp: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename = "assistant", rename_all = "camelCase")]
pub struct AssistantMessage {
  #[serde(default, deserialize_with = "null_as_default")]
  pub content: Vec<AssistantContentBlock>,
  pub api: Api,
  pub provider: ProviderId,
  pub model: Arc<str>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub response_model: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub response_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub provider_thinking_level: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thinking_level: Option<ModelThinkingLevel>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub diagnostics: Option<Vec<AssistantMessageDiagnostic>>,
  pub usage: Usage,
  pub stop_reason: StopReason,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub deferred: Option<DeferredHandle>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub error_message: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub raw_stop_reason: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub end_turn: Option<bool>,
  pub timestamp: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub duration_ms: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub timing: Option<ResponseTiming>,
}

impl AssistantMessage {
  pub fn tool_calls(&self) -> impl Iterator<Item = &ToolCall> {
    self.content.iter().filter_map(|block| match block {
      AssistantContentBlock::ToolCall(call) => Some(call),
      AssistantContentBlock::Text(_) | AssistantContentBlock::Thinking(_) => None,
    })
  }
}

string_enum! {
    pub enum NestedToolCallStatus {
        Ok => "ok",
        Error => "error",
        Unfinished => "unfinished",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NestedToolCallRecord {
  pub id: String,
  pub name: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub arguments: Option<JsonObject>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub arguments_bytes: Option<u64>,
  pub status: NestedToolCallStatus,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "super::js_number::option::serialize"
  )]
  pub duration_ms: Option<f64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NestedToolCalls {
  pub calls: Vec<NestedToolCallRecord>,
  pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename = "toolResult", rename_all = "camelCase")]
pub struct ToolResultMessage {
  pub tool_call_id: String,
  pub tool_name: String,
  #[serde(default, deserialize_with = "null_as_default")]
  pub content: Vec<UserContentBlock>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    deserialize_with = "present_json"
  )]
  pub details: Option<JsonValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub usage: Option<Usage>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub nested_calls: Option<NestedToolCalls>,
  pub is_error: bool,
  pub timestamp: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub duration_ms: Option<u64>,
}

// Mirrors the TS `Message` union by value, as every caller builds and matches it.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
#[serde(from = "MessageWire")]
pub enum Message {
  System(SystemMessage),
  User(UserMessage),
  Assistant(AssistantMessage),
  ToolResult(ToolResultMessage),
}

// Deserialization mirror of `Message`.
#[allow(clippy::large_enum_variant)]
#[derive(Deserialize)]
#[serde(tag = "role")]
enum MessageWire {
  #[serde(rename = "system")]
  System(SystemMessage),
  #[serde(rename = "user")]
  User(UserMessage),
  #[serde(rename = "assistant")]
  Assistant(AssistantMessage),
  #[serde(rename = "toolResult")]
  ToolResult(ToolResultMessage),
}

impl From<MessageWire> for Message {
  fn from(wire: MessageWire) -> Self {
    match wire {
      MessageWire::System(message) => Self::System(message),
      MessageWire::User(message) => Self::User(message),
      MessageWire::Assistant(message) => Self::Assistant(message),
      MessageWire::ToolResult(message) => Self::ToolResult(message),
    }
  }
}

impl Message {
  #[must_use]
  pub const fn role(&self) -> &'static str {
    match self {
      Self::System(_) => "system",
      Self::User(_) => "user",
      Self::Assistant(_) => "assistant",
      Self::ToolResult(_) => "toolResult",
    }
  }

  #[must_use]
  pub const fn timestamp(&self) -> u64 {
    match self {
      Self::System(message) => message.timestamp,
      Self::User(message) => message.timestamp,
      Self::Assistant(message) => message.timestamp,
      Self::ToolResult(message) => message.timestamp,
    }
  }

  #[must_use]
  pub const fn as_system(&self) -> Option<&SystemMessage> {
    match self {
      Self::System(message) => Some(message),
      Self::User(_) | Self::Assistant(_) | Self::ToolResult(_) => None,
    }
  }

  #[must_use]
  pub const fn as_assistant(&self) -> Option<&AssistantMessage> {
    match self {
      Self::Assistant(message) => Some(message),
      Self::System(_) | Self::User(_) | Self::ToolResult(_) => None,
    }
  }
}

impl From<SystemMessage> for Message {
  fn from(message: SystemMessage) -> Self {
    Self::System(message)
  }
}

impl From<UserMessage> for Message {
  fn from(message: UserMessage) -> Self {
    Self::User(message)
  }
}

impl From<AssistantMessage> for Message {
  fn from(message: AssistantMessage) -> Self {
    Self::Assistant(message)
  }
}

impl From<ToolResultMessage> for Message {
  fn from(message: ToolResultMessage) -> Self {
    Self::ToolResult(message)
  }
}

#[cfg(test)]
mod tests {
  use super::DiagnosticKind;

  #[test]
  fn diagnostic_kind_round_trips_known_and_unknown_words() {
    let known = DiagnosticKind::parse("provider_stream_failure");
    assert_eq!(known, DiagnosticKind::ProviderStreamFailure);
    assert_eq!(
      serde_json::to_string(&known).expect("serialize"),
      "\"provider_stream_failure\""
    );
    let unknown = DiagnosticKind::parse("new_diagnostic");
    assert_eq!(unknown, DiagnosticKind::Other("new_diagnostic".to_owned()));
    assert_eq!(
      serde_json::to_string(&unknown).expect("serialize"),
      "\"new_diagnostic\""
    );
  }
}
