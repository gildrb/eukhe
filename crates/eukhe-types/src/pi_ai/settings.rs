use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::string_enum::string_enum;
use super::JsonObject;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolChoice {
  Auto,
  None,
  Required,
  Tool(String),
}

string_enum! {
    pub enum ThinkingLevel {
        Minimal => "minimal",
        Low => "low",
        Medium => "medium",
        High => "high",
        Xhigh => "xhigh",
        Max => "max",
    }
}

string_enum! {
    pub enum ModelThinkingLevel {
        Off => "off",
        Minimal => "minimal",
        Low => "low",
        Medium => "medium",
        High => "high",
        Xhigh => "xhigh",
        Max => "max",
    }
}

impl From<ThinkingLevel> for ModelThinkingLevel {
  fn from(level: ThinkingLevel) -> Self {
    Self::parse(level.as_str()).expect("ThinkingLevel is a ModelThinkingLevel wire word")
  }
}

impl ModelThinkingLevel {
  #[must_use]
  pub const fn wire_name(self) -> &'static str {
    self.as_str()
  }

  #[must_use]
  pub const fn reasoning(self) -> Option<ThinkingLevel> {
    match self {
      Self::Off => None,
      Self::Minimal => Some(ThinkingLevel::Minimal),
      Self::Low => Some(ThinkingLevel::Low),
      Self::Medium => Some(ThinkingLevel::Medium),
      Self::High => Some(ThinkingLevel::High),
      Self::Xhigh => Some(ThinkingLevel::Xhigh),
      Self::Max => Some(ThinkingLevel::Max),
    }
  }
}

pub type ThinkingLevelMap = IndexMap<ModelThinkingLevel, Option<String>>;

pub type SamplingParams = JsonObject;

pub type SamplingParamsByThinkingLevel = IndexMap<ModelThinkingLevel, SamplingParams>;

string_enum! {
    pub enum ChatTemplateVar {
        ThinkingEnabled => "thinking.enabled",
        ThinkingEffort => "thinking.effort",
        ThinkingBudget => "thinking.budget",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTemplateVarRef {
  #[serde(rename = "$var")]
  pub var: ChatTemplateVar,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub omit_when_off: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ChatTemplateKwargValue {
  String(String),
  Number(#[serde(serialize_with = "super::js_number::serialize")] f64),
  Bool(bool),
  Null,
  Var(ChatTemplateVarRef),
}

string_enum! {
    pub enum ThinkingTokenBudgetField {
        ThinkingTokenBudget => "thinking_token_budget",
        ThinkingBudget => "thinking_budget",
        ThinkingBudgetTokens => "thinking_budget_tokens",
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThinkingBudgets {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub minimal: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub low: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub medium: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub high: Option<u64>,
}

string_enum! {
    pub enum CacheRetention {
        None => "none",
        Short => "short",
        Long => "long",
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelPromptCache {
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "super::js_number::option::serialize"
  )]
  pub short: Option<f64>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "super::js_number::option::serialize"
  )]
  pub long: Option<f64>,
}

string_enum! {
    pub enum Transport {
        Sse => "sse",
        Websocket => "websocket",
        WebsocketCached => "websocket-cached",
        Auto => "auto",
    }
}

pub type ProviderEnv = IndexMap<String, String>;

pub type ProviderHeaders = IndexMap<String, Option<String>>;

string_enum! {
    pub enum SessionAffinityFormat {
        OpenAI => "openai",
        OpenAINoSession => "openai-nosession",
        OpenRouter => "openrouter",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderResponse {
  pub status: u16,
  pub headers: IndexMap<String, String>,
}

string_enum! {
    pub enum ServiceTier {
        Auto => "auto",
        Default => "default",
        Flex => "flex",
        Scale => "scale",
        Priority => "priority",
    }
}
