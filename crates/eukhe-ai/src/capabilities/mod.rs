use std::fmt;

use eukhe_types::pi_ai::{JsonValue, Modality};
use serde::Serialize;

use crate::quirks::{Lookup, Quirks};
use crate::types::{Model, ProviderRequestOptions};
use crate::utils::diagnostics::Thrown;

pub(crate) mod anthropic;
pub(crate) mod chatgpt;
pub(crate) mod deepseek;
pub(crate) mod google;
pub(crate) mod http;
pub(crate) mod llama_cpp;
#[cfg(test)]
pub(crate) mod mock_server;
pub(crate) mod openai;
pub(crate) mod openrouter;
pub(crate) mod xai;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
  CountTokens,
  ListModels,
  Embed,
  GenerateImage,
  Tokenize,
  Usage,
  WebSearch,
  Compact,
}

impl Capability {
  pub const ALL: [Self; 8] = [
    Self::CountTokens,
    Self::ListModels,
    Self::Embed,
    Self::GenerateImage,
    Self::Tokenize,
    Self::Usage,
    Self::WebSearch,
    Self::Compact,
  ];

  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::CountTokens => "count_tokens",
      Self::ListModels => "list_models",
      Self::Embed => "embed",
      Self::GenerateImage => "generate_image",
      Self::Tokenize => "tokenize",
      Self::Usage => "usage",
      Self::WebSearch => "web_search",
      Self::Compact => "compact",
    }
  }
}

impl fmt::Display for Capability {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(self.as_str())
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Dialect {
  Anthropic,
  #[serde(rename = "openai")]
  OpenAi,
  Google,
  LlamaCpp,
  Xai,
  #[serde(rename = "openrouter")]
  OpenRouter,
  #[serde(rename = "deepseek")]
  DeepSeek,
  #[serde(rename = "chatgpt")]
  ChatGpt,
}

impl Dialect {
  pub const ALL: [Self; 8] = [
    Self::Anthropic,
    Self::OpenAi,
    Self::Google,
    Self::LlamaCpp,
    Self::Xai,
    Self::OpenRouter,
    Self::DeepSeek,
    Self::ChatGpt,
  ];

  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Anthropic => "anthropic",
      Self::OpenAi => "openai",
      Self::Google => "google",
      Self::LlamaCpp => "llama-cpp",
      Self::Xai => "xai",
      Self::OpenRouter => "openrouter",
      Self::DeepSeek => "deepseek",
      Self::ChatGpt => "chatgpt",
    }
  }

  #[must_use]
  pub fn parse(name: &str) -> Option<Self> {
    Self::ALL
      .into_iter()
      .find(|dialect| dialect.as_str() == name)
  }

  #[must_use]
  pub const fn endpoint(self, capability: Capability) -> Option<&'static str> {
    match (self, capability) {
      (Self::Anthropic, Capability::CountTokens) => Some("POST /v1/messages/count_tokens"),
      (Self::Anthropic | Self::OpenAi, Capability::ListModels) => Some("GET /v1/models"),
      (Self::Anthropic, Capability::WebSearch) => {
        Some("POST /v1/messages (web_search_20250305 tool)")
      }
      (Self::OpenAi, Capability::CountTokens) => Some("POST /v1/responses/input_tokens"),
      (Self::OpenAi, Capability::Embed) => Some("POST /v1/embeddings"),
      (Self::OpenAi, Capability::GenerateImage) => Some("POST /v1/images/generations"),
      (Self::OpenAi, Capability::WebSearch) => Some("POST /v1/responses (web_search tool)"),
      (Self::OpenAi, Capability::Compact) => Some("POST /v1/responses/compact"),
      (Self::Google, Capability::CountTokens) => Some("POST /models/{model}:countTokens"),
      (Self::Google, Capability::ListModels) => Some("GET /models"),
      (Self::Google, Capability::Embed) => Some("POST /models/{model}:batchEmbedContents"),
      (Self::Google, Capability::WebSearch) => {
        Some("POST /models/{model}:generateContent (google_search tool)")
      }
      (Self::LlamaCpp, Capability::CountTokens) => Some("POST /apply-template, POST /tokenize"),
      (Self::LlamaCpp, Capability::Tokenize) => Some("POST /tokenize"),
      (Self::Xai, Capability::Tokenize) => Some("POST /v1/tokenize-text"),
      (Self::OpenRouter, Capability::GenerateImage) => {
        Some("POST /v1/chat/completions (image models)")
      }
      (Self::OpenRouter, Capability::Usage) => Some("GET /v1/key"),
      (Self::DeepSeek, Capability::Usage) => Some("GET /user/balance"),
      (Self::ChatGpt, Capability::ListModels) => Some("GET /codex/models"),
      (
        Self::Anthropic,
        Capability::Embed
        | Capability::GenerateImage
        | Capability::Tokenize
        | Capability::Usage
        | Capability::Compact,
      )
      | (Self::OpenAi, Capability::Tokenize | Capability::Usage)
      | (
        Self::Google,
        Capability::GenerateImage | Capability::Tokenize | Capability::Usage | Capability::Compact,
      )
      | (
        Self::LlamaCpp,
        Capability::ListModels
        | Capability::Embed
        | Capability::GenerateImage
        | Capability::Usage
        | Capability::WebSearch
        | Capability::Compact,
      )
      | (
        Self::Xai,
        Capability::CountTokens
        | Capability::ListModels
        | Capability::Embed
        | Capability::GenerateImage
        | Capability::Usage
        | Capability::WebSearch
        | Capability::Compact,
      )
      | (
        Self::OpenRouter,
        Capability::CountTokens
        | Capability::ListModels
        | Capability::Embed
        | Capability::Tokenize
        | Capability::WebSearch
        | Capability::Compact,
      )
      | (
        Self::DeepSeek,
        Capability::CountTokens
        | Capability::ListModels
        | Capability::Embed
        | Capability::GenerateImage
        | Capability::Tokenize
        | Capability::WebSearch
        | Capability::Compact,
      )
      | (
        Self::ChatGpt,
        Capability::CountTokens
        | Capability::Embed
        | Capability::GenerateImage
        | Capability::Tokenize
        | Capability::Usage
        | Capability::WebSearch
        | Capability::Compact,
      ) => None,
    }
  }
}

impl fmt::Display for Dialect {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(self.as_str())
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "support", rename_all = "snake_case")]
pub enum Support {
  Native {
    dialect: Dialect,
    endpoint: &'static str,
  },
  Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CapabilitySupport {
  pub capability: Capability,
  #[serde(flatten)]
  pub support: Support,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
  pub provider: String,
  pub api: String,
  pub base_url: String,
  pub entries: Vec<CapabilitySupport>,
}

impl Capabilities {
  #[must_use]
  pub fn support(&self, capability: Capability) -> Support {
    self
      .entries
      .iter()
      .find(|entry| entry.capability == capability)
      .map_or(Support::Unsupported, |entry| entry.support)
  }
}

#[must_use]
pub fn capabilities_of(model: &Model) -> Capabilities {
  let quirks = Quirks::for_lookup(model, Lookup::Capabilities);
  Capabilities {
    provider: model.provider.as_str().to_owned(),
    api: model.api.as_str().to_owned(),
    base_url: model.base_url.clone(),
    entries: Capability::ALL
      .into_iter()
      .map(|capability| CapabilitySupport {
        capability,
        support: quirks
          .endpoint(capability)
          .and_then(|dialect| {
            dialect
              .endpoint(capability)
              .map(|endpoint| Support::Native { dialect, endpoint })
          })
          .unwrap_or(Support::Unsupported),
      })
      .collect(),
  }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("provider `{provider}` does not support {capability}")]
pub struct Unsupported {
  pub capability: Capability,
  pub provider: String,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum CapabilityError {
  #[error(transparent)]
  Unsupported(#[from] Unsupported),
  #[error("{0}")]
  Request(Thrown),
}

impl From<Thrown> for CapabilityError {
  fn from(error: Thrown) -> Self {
    Self::Request(error)
  }
}

#[derive(Debug, Clone, Default)]
pub struct CapabilityOptions {
  pub request: ProviderRequestOptions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenCount {
  pub input_tokens: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedModel {
  pub id: String,
  pub name: Option<String>,
  pub context_window: Option<u64>,
  pub max_output_tokens: Option<u64>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub reasoning: Option<bool>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub input: Option<Vec<Modality>>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub chat: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbedRequest {
  pub model: String,
  pub inputs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Embeddings {
  pub model: String,
  pub vectors: Vec<Vec<f64>>,
  pub input_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRequest {
  pub model: String,
  pub prompt: String,
  pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GeneratedImage {
  Base64 {
    data: String,
    mime_type: Option<String>,
  },
  Url {
    url: String,
  },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GeneratedImages {
  pub images: Vec<GeneratedImage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Tokens {
  pub ids: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Balance {
  pub currency: String,
  pub total: String,
  pub granted: String,
  pub topped_up: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AccountUsage {
  Credits {
    label: Option<String>,
    used: f64,
    limit: Option<f64>,
    remaining: Option<f64>,
    free_tier: bool,
  },
  Balance {
    available: bool,
    balances: Vec<Balance>,
  },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSearchRequest {
  pub query: String,
  pub max_searches: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WebSource {
  pub url: String,
  pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WebSearchResult {
  pub answer: String,
  pub sources: Vec<WebSource>,
}

impl WebSearchResult {
  fn new(answer: String) -> Self {
    Self {
      answer,
      sources: Vec::new(),
    }
  }

  fn add_text(&mut self, part: &JsonValue) {
    if let Some(text) = part.get("text").and_then(JsonValue::as_str) {
      self.answer.push_str(text);
    }
  }

  fn add_source(&mut self, entry: &JsonValue, url_field: &str) {
    let Some(url) = entry.get(url_field).and_then(JsonValue::as_str) else {
      return;
    };
    if self.sources.iter().any(|source| source.url == url) {
      return;
    }
    self.sources.push(WebSource {
      url: url.to_owned(),
      title: entry
        .get("title")
        .and_then(JsonValue::as_str)
        .map(str::to_owned),
    });
  }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Compaction {
  pub items: Vec<JsonValue>,
}
