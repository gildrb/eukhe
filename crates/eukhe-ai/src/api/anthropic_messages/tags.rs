use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EventType {
  MessageStart,
  MessageDelta,
  MessageStop,
  ContentBlockStart,
  ContentBlockDelta,
  ContentBlockStop,
  Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BlockType {
  Text,
  Image,
  Thinking,
  RedactedThinking,
  ToolUse,
  ToolResult,
  ToolAddition,
  ToolRemoval,
  Fallback,
  WebSearchToolResult,
  WebSearchResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub(crate) enum DeltaType {
  #[serde(rename = "text_delta")]
  Text,
  #[serde(rename = "thinking_delta")]
  Thinking,
  #[serde(rename = "input_json_delta")]
  InputJson,
  #[serde(rename = "signature_delta")]
  Signature,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ThinkingType {
  Adaptive,
  Enabled,
  BetweenTools,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
  User,
  System,
  Assistant,
}
