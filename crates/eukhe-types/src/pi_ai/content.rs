use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize};

use super::string_enum::string_enum;
use super::JsonObject;

string_enum! {
    pub enum CacheBreakpoint {
        Ephemeral => "ephemeral",
    }
}

string_enum! {
    pub enum TextSignaturePhase {
        Commentary => "commentary",
        FinalAnswer => "final_answer",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextSignatureV1 {
  pub v: u8,
  pub id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub phase: Option<TextSignaturePhase>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename = "text", rename_all = "camelCase")]
pub struct TextContent {
  pub text: Arc<str>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub text_signature: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cache_breakpoint: Option<CacheBreakpoint>,
}

impl TextContent {
  #[must_use]
  pub fn new(text: impl Into<Arc<str>>) -> Self {
    Self {
      text: text.into(),
      text_signature: None,
      cache_breakpoint: None,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename = "thinking", rename_all = "camelCase")]
pub struct ThinkingContent {
  pub thinking: Arc<str>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thinking_signature: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub redacted: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename = "image", rename_all = "camelCase")]
pub struct ImageContent {
  pub data: String,
  pub mime_type: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "type", rename = "toolCall", rename_all = "camelCase")]
pub struct ToolCall {
  pub id: String,
  pub name: String,
  pub arguments: JsonObject,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thought_signature: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub namespace: Option<String>,
}

pub trait ContentBlockText {
  fn text_block(&self) -> Option<&str>;
  fn block_type(&self) -> &'static str;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
#[serde(from = "UserContentBlockWire")]
pub enum UserContentBlock {
  Text(TextContent),
  Image(ImageContent),
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum UserContentBlockWire {
  #[serde(rename = "text")]
  Text(TextContent),
  #[serde(rename = "image")]
  Image(ImageContent),
}

impl From<UserContentBlockWire> for UserContentBlock {
  fn from(wire: UserContentBlockWire) -> Self {
    match wire {
      UserContentBlockWire::Text(block) => Self::Text(block),
      UserContentBlockWire::Image(block) => Self::Image(block),
    }
  }
}

impl ContentBlockText for UserContentBlock {
  fn text_block(&self) -> Option<&str> {
    match self {
      Self::Text(block) => Some(&block.text),
      Self::Image(_) => None,
    }
  }

  fn block_type(&self) -> &'static str {
    match self {
      Self::Text(_) => "text",
      Self::Image(_) => "image",
    }
  }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
#[serde(from = "AssistantContentBlockWire")]
pub enum AssistantContentBlock {
  Text(TextContent),
  Thinking(ThinkingContent),
  ToolCall(ToolCall),
}

#[derive(Deserialize)]
#[serde(tag = "type")]
enum AssistantContentBlockWire {
  #[serde(rename = "text")]
  Text(TextContent),
  #[serde(rename = "thinking")]
  Thinking(ThinkingContent),
  #[serde(rename = "toolCall")]
  ToolCall(ToolCall),
}

impl From<AssistantContentBlockWire> for AssistantContentBlock {
  fn from(wire: AssistantContentBlockWire) -> Self {
    match wire {
      AssistantContentBlockWire::Text(block) => Self::Text(block),
      AssistantContentBlockWire::Thinking(block) => Self::Thinking(block),
      AssistantContentBlockWire::ToolCall(block) => Self::ToolCall(block),
    }
  }
}

impl AssistantContentBlock {
  #[must_use]
  pub const fn type_name(&self) -> &'static str {
    match self {
      Self::Text(_) => "text",
      Self::Thinking(_) => "thinking",
      Self::ToolCall(_) => "toolCall",
    }
  }
}

impl ContentBlockText for AssistantContentBlock {
  fn text_block(&self) -> Option<&str> {
    match self {
      Self::Text(block) => Some(&block.text),
      Self::Thinking(_) | Self::ToolCall(_) => None,
    }
  }

  fn block_type(&self) -> &'static str {
    self.type_name()
  }
}

impl ContentBlockText for TextContent {
  fn text_block(&self) -> Option<&str> {
    Some(&self.text)
  }

  fn block_type(&self) -> &'static str {
    "text"
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UserContent {
  Text(String),
  Blocks(Vec<UserContentBlock>),
}

impl Default for UserContent {
  /// The empty block list that lax deserialization uses for null/missing content.
  fn default() -> Self {
    Self::Blocks(Vec::new())
  }
}

impl From<String> for UserContent {
  fn from(text: String) -> Self {
    Self::Text(text)
  }
}

impl From<&str> for UserContent {
  fn from(text: &str) -> Self {
    Self::Text(text.to_owned())
  }
}

impl From<Vec<UserContentBlock>> for UserContent {
  fn from(blocks: Vec<UserContentBlock>) -> Self {
    Self::Blocks(blocks)
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SystemContent {
  Text(String),
  Blocks(Vec<TextContent>),
}

impl Default for SystemContent {
  fn default() -> Self {
    Self::Text(String::new())
  }
}

impl From<String> for SystemContent {
  fn from(text: String) -> Self {
    Self::Text(text)
  }
}

impl From<&str> for SystemContent {
  fn from(text: &str) -> Self {
    Self::Text(text.to_owned())
  }
}

pub(crate) fn null_as_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
  D: Deserializer<'de>,
  T: Deserialize<'de> + Default,
{
  Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}
