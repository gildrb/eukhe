use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::pi_ai::ResponseTiming;
use crate::{JsNumber, JsonMap};

pub use crate::pi_ai::Api;

pub type Provider = String;

pub use crate::pi_ai::ModelThinkingLevel;

pub type ThinkingLevelMap = std::collections::BTreeMap<ModelThinkingLevel, Option<String>>;

pub use crate::pi_ai::Transport;

pub use crate::pi_ai::ServiceTier;

pub use crate::pi_ai::CacheBreakpoint;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextContent {
  pub text: Arc<str>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub text_signature: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cache_breakpoint: Option<CacheBreakpoint>,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThinkingContent {
  pub thinking: Arc<str>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thinking_signature: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub redacted: Option<bool>,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageContent {
  pub data: String,
  #[serde(rename = "mimeType")]
  pub mime_type: String,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
  pub id: String,
  pub name: String,
  pub arguments: JsonMap,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thought_signature: Option<String>,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UserContentBlock {
  Text(TextContent),
  Image(ImageContent),
  Raw(Value),
}

impl Serialize for UserContentBlock {
  fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    match self {
      Self::Text(text) => serialize_tagged_block("text", text, serializer),
      Self::Image(image) => serialize_tagged_block("image", image, serializer),
      Self::Raw(value) => value.serialize(serializer),
    }
  }
}

fn serialize_tagged_block<T: Serialize, S: serde::Serializer>(
  tag: &str,
  content: &T,
  serializer: S,
) -> Result<S::Ok, S::Error> {
  let mut value = serde_json::to_value(content).map_err(<S::Error as serde::ser::Error>::custom)?;
  let Some(map) = value.as_object_mut() else {
    return Err(<S::Error as serde::ser::Error>::custom(
      "content block must serialize to an object",
    ));
  };
  map.insert("type".to_string(), Value::String(tag.to_string()));
  value.serialize(serializer)
}

fn block_payload(mut map: JsonMap) -> Value {
  map.remove("type");
  Value::Object(map)
}

impl<'de> Deserialize<'de> for UserContentBlock {
  fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let value = Value::deserialize(deserializer)?;
    let Value::Object(map) = value else {
      return Ok(Self::Raw(value));
    };
    let block = match map.get("type").and_then(Value::as_str) {
      Some("text") => serde_json::from_value(block_payload(map)).map(Self::Text),
      Some("image") => serde_json::from_value(block_payload(map)).map(Self::Image),
      _ => return Ok(Self::Raw(Value::Object(map))),
    };
    block.map_err(<D::Error as serde::de::Error>::custom)
  }
}

impl UserContentBlock {
  #[must_use]
  pub fn tagged_text(&self) -> Option<&str> {
    match self {
      Self::Text(content) => Some(&content.text),
      Self::Image(_) | Self::Raw(_) => None,
    }
  }

  pub fn text(&self) -> Option<&str> {
    match self {
      Self::Text(content) => Some(&*content.text),
      Self::Image(_) => None,
      Self::Raw(raw) => raw.get("text").and_then(Value::as_str),
    }
  }

  pub fn image(&self) -> Option<(&str, &str)> {
    match self {
      Self::Image(content) => Some((content.data.as_str(), content.mime_type.as_str())),
      Self::Text(_) => None,
      Self::Raw(raw) => {
        let data = raw.get("data").and_then(Value::as_str)?;
        let mime_type = raw.get("mimeType").and_then(Value::as_str)?;
        Some((data, mime_type))
      }
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AssistantContentBlock {
  Text(TextContent),
  Thinking(ThinkingContent),
  ToolCall(ToolCall),
}

impl AssistantContentBlock {
  #[must_use]
  pub fn text(&self) -> Option<&str> {
    match self {
      Self::Text(content) => Some(&content.text),
      Self::Thinking(_) | Self::ToolCall(_) => None,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UserContent {
  Text(String),
  Blocks(Vec<UserContentBlock>),
}

impl UserContent {
  #[must_use]
  pub fn loose_text(&self) -> String {
    match self {
      Self::Text(text) => text.clone(),
      Self::Blocks(blocks) => blocks.iter().filter_map(UserContentBlock::text).collect(),
    }
  }

  #[must_use]
  pub fn tagged_text_joined(&self, separator: &str) -> String {
    match self {
      Self::Text(text) => text.clone(),
      Self::Blocks(blocks) => blocks
        .iter()
        .filter_map(UserContentBlock::tagged_text)
        .collect::<Vec<_>>()
        .join(separator),
    }
  }

  #[must_use]
  pub fn text(&self) -> String {
    self.tagged_text_joined(" ")
  }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageCost {
  pub input: JsNumber,
  pub output: JsNumber,
  #[serde(rename = "cacheRead")]
  pub cache_read: JsNumber,
  #[serde(rename = "cacheWrite")]
  pub cache_write: JsNumber,
  pub total: JsNumber,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
  pub input: u64,
  pub output: u64,
  #[serde(rename = "cacheRead")]
  pub cache_read: u64,
  #[serde(rename = "cacheWrite")]
  pub cache_write: u64,
  #[serde(rename = "totalTokens")]
  pub total_tokens: u64,
  pub cost: UsageCost,
}

impl Usage {
  pub fn add_usage(&mut self, usage: &Usage) {
    self.input = self.input.saturating_add(usage.input);
    self.output = self.output.saturating_add(usage.output);
    self.cache_read = self.cache_read.saturating_add(usage.cache_read);
    self.cache_write = self.cache_write.saturating_add(usage.cache_write);
    self.total_tokens = self.total_tokens.saturating_add(usage.total_tokens);
    let add_cost = |left: JsNumber, right: JsNumber| JsNumber::from(left.as_f64() + right.as_f64());
    self.cost.input = add_cost(self.cost.input, usage.cost.input);
    self.cost.output = add_cost(self.cost.output, usage.cost.output);
    self.cost.cache_read = add_cost(self.cost.cache_read, usage.cost.cache_read);
    self.cost.cache_write = add_cost(self.cost.cache_write, usage.cost.cache_write);
    self.cost.total = add_cost(self.cost.total, usage.cost.total);
  }

  pub fn subtract_usage(&mut self, usage: &Usage) {
    self.input = self.input.saturating_sub(usage.input);
    self.output = self.output.saturating_sub(usage.output);
    self.cache_read = self.cache_read.saturating_sub(usage.cache_read);
    self.cache_write = self.cache_write.saturating_sub(usage.cache_write);
    self.total_tokens = self.total_tokens.saturating_sub(usage.total_tokens);
    let sub_cost =
      |left: JsNumber, right: JsNumber| JsNumber::from((left.as_f64() - right.as_f64()).max(0.0));
    self.cost.input = sub_cost(self.cost.input, usage.cost.input);
    self.cost.output = sub_cost(self.cost.output, usage.cost.output);
    self.cost.cache_read = sub_cost(self.cost.cache_read, usage.cost.cache_read);
    self.cost.cache_write = sub_cost(self.cost.cache_write, usage.cost.cache_write);
    self.cost.total = sub_cost(self.cost.total, usage.cost.total);
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StopReason {
  Stop,
  Length,
  #[serde(alias = "tool_calls")]
  ToolUse,
  Error,
  Aborted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserMessage {
  pub content: UserContent,
  pub timestamp: u64,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantMessageDiagnostic {
  #[serde(rename = "type")]
  pub type_: crate::pi_ai::DiagnosticKind,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub timestamp: Option<u64>,
  pub error: Option<DiagnosticErrorInfo>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<JsonMap>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticErrorInfo {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub name: Option<String>,
  pub message: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub stack: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub code: Option<DiagnosticCode>,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DiagnosticCode {
  Str(String),
  Num(JsNumber),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantMessage {
  pub content: Vec<AssistantContentBlock>,
  pub api: Api,
  pub provider: Provider,
  pub model: Arc<str>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub response_model: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub response_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub diagnostics: Option<Vec<AssistantMessageDiagnostic>>,
  pub usage: Usage,
  pub stop_reason: StopReason,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub stop_reason_raw: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub error_message: Option<String>,
  pub timestamp: u64,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub timing: Option<ResponseTiming>,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResultMessage {
  pub tool_call_id: String,
  #[serde(default, skip_serializing_if = "String::is_empty")]
  pub tool_name: String,
  pub content: Vec<UserContentBlock>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub details: Option<Value>,
  #[serde(rename = "isError")]
  pub is_error: bool,
  pub timestamp: u64,
  #[serde(flatten)]
  pub rest: JsonMap,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCost {
  pub input: JsNumber,
  pub output: JsNumber,
  #[serde(rename = "cacheRead")]
  pub cache_read: JsNumber,
  #[serde(rename = "cacheWrite")]
  pub cache_write: JsNumber,
}

pub use crate::pi_ai::Modality as ModelInput;

mod compat;
pub use compat::{
  AnthropicMessagesCompat, CacheControlFormat, CompatKind, MaxTokensField, ModelCompat,
  OpenAiCompletionsCompat, OpenAiResponsesCompat, ThinkingFormat,
};

mod routing;
pub use routing::{
  DataCollection, NumOrString, OpenRouterMaxPrice, OpenRouterRouting, OpenRouterSort,
  OpenRouterThreshold, VercelGatewayRouting,
};
#[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip predicate ABI takes the field by reference
fn is_false(value: &bool) -> bool {
  !*value
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
  pub id: Arc<str>,
  pub name: Arc<str>,
  pub api: Api,
  pub provider: Provider,
  #[serde(rename = "baseUrl")]
  pub base_url: String,
  pub reasoning: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thinking_level_map: Option<ThinkingLevelMap>,
  pub input: Vec<ModelInput>,
  pub cost: ModelCost,
  #[serde(rename = "contextWindow")]
  pub context_window: u64,
  #[serde(rename = "maxTokens")]
  pub max_tokens: u64,
  #[serde(default, skip_serializing_if = "is_false")]
  pub max_tokens_explicit: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub featured: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub headers: Option<std::collections::BTreeMap<String, String>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub compat: Option<ModelCompat>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub int: Option<JsNumber>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub tps: Option<JsNumber>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountOffer {
  Offered,
  NotOffered,
  #[default]
  NotRefreshed,
}

impl AccountOffer {
  #[must_use]
  pub fn is_not_refreshed(&self) -> bool {
    match self {
      Self::NotRefreshed => true,
      Self::Offered | Self::NotOffered => false,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
  #[serde(flatten)]
  pub model: Model,
  pub thinking_levels: Vec<ModelThinkingLevel>,
  pub service_tiers: Vec<ServiceTier>,
  #[serde(default, skip_serializing_if = "AccountOffer::is_not_refreshed")]
  pub account: AccountOffer,
}

#[cfg(test)]
mod tests;
