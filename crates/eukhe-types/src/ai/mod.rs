//! Model-facing AI message surface, ported from `packages/ai/src/types.ts`.
//!
//! Field names and JSON shapes match the TypeScript wire format exactly
//! (camelCase keys, `type`-tagged content blocks, `role`-tagged messages).

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::pi_ai::ResponseTiming;
use crate::{JsNumber, JsonMap};

// ---------------------------------------------------------------------------
// APIs and providers
// ---------------------------------------------------------------------------

pub use crate::pi_ai::Api;

/// TS `Provider`: the wire value is an arbitrary string.
pub type Provider = String;

// ---------------------------------------------------------------------------
// Thinking levels
// ---------------------------------------------------------------------------

/// Reasoning effort levels plus the explicit `off` value used by agent state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelThinkingLevel {
    Off,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl ModelThinkingLevel {
    /// The wire name shared by the `thinkingLevelMap` keys, the CLI
    /// `--thinking` values, and the daemon `create` config (`"off"`,
    /// `"minimal"`, ...).
    #[must_use]
    pub fn wire_name(self) -> &'static str {
        match self {
            ModelThinkingLevel::Off => "off",
            ModelThinkingLevel::Minimal => "minimal",
            ModelThinkingLevel::Low => "low",
            ModelThinkingLevel::Medium => "medium",
            ModelThinkingLevel::High => "high",
            ModelThinkingLevel::Xhigh => "xhigh",
            ModelThinkingLevel::Max => "max",
        }
    }

    /// Parse a level from its wire name ([`Self::wire_name`]); `None` for a
    /// name outside the vocabulary. This reads the vocabulary only: which
    /// levels a model supports comes from the eukhe-ai quirks rulebook.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::deserialize(serde::de::value::StrDeserializer::<serde::de::value::Error>::new(name))
            .ok()
    }
}

/// Maps Eukhe thinking levels to provider/model-specific values.
/// `None` values mark a level as unsupported.
///
/// Ordered (`BTreeMap`): the map serializes into wire JSON (the model
/// catalog) and unordered iteration would leak random key order into the
/// bytes.
pub type ThinkingLevelMap = std::collections::BTreeMap<ModelThinkingLevel, Option<String>>;

// ---------------------------------------------------------------------------
// Provider options
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Transport {
    Sse,
    Websocket,
    #[serde(rename = "websocket-cached")]
    WebsocketCached,
    Auto,
}

/// TS `ServiceTier = "auto" | "default" | "flex" | "scale" | "priority" | null`.
/// The wire value can be absent or an explicit null, both mapping to `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServiceTier {
    Auto,
    Default,
    Flex,
    Scale,
    Priority,
}

impl ServiceTier {
    /// Every tier, in the order pickers list them.
    pub const ALL: [ServiceTier; 5] = [
        Self::Auto,
        Self::Default,
        Self::Flex,
        Self::Scale,
        Self::Priority,
    ];

    /// The wire name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Default => "default",
            Self::Flex => "flex",
            Self::Scale => "scale",
            Self::Priority => "priority",
        }
    }
}

// ---------------------------------------------------------------------------
// Content blocks
// ---------------------------------------------------------------------------

/// An explicit prompt-cache breakpoint on a content block: a cacheable
/// prefix of the request may end right after the marked block. Providers
/// with explicit cache marks (Anthropic `cache_control`, Bedrock
/// `cachePoint`, `OpenAI` Responses `prompt_cache_breakpoint`) emit one mark
/// per marked block within their per-request mark budget; providers without
/// explicit marks ignore it. The chat memory marks the pieces of its view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheBreakpoint {
    /// The provider's default (shortest) cache lifetime.
    Ephemeral,
}

/// Text content block (`type: "text"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextContent {
    pub text: Arc<str>,
    /// `OpenAI` Responses message metadata: a legacy id string or a
    /// `TextSignatureV1` JSON payload (TS wire key `textSignature`; the
    /// camelCase rename keeps the provider signature attached to the block
    /// across wire-shape round trips and matches the TS session files and
    /// event frames).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_signature: Option<String>,
    /// An explicit prompt-cache breakpoint after this block (wire key
    /// `cacheBreakpoint`; absent on every unmarked block).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_breakpoint: Option<CacheBreakpoint>,
    #[serde(flatten)]
    pub rest: JsonMap,
}

/// Thinking content block (`type: "thinking"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThinkingContent {
    pub thinking: Arc<str>,
    /// Provider reasoning item id (e.g. `OpenAI` Responses), or the encoded
    /// reasoning-details payload for redacted blocks. TS wire key
    /// `thinkingSignature`; the camelCase rename keeps the provider
    /// signature attached to the block across wire-shape round trips (a
    /// `snake_case` key would be dropped by camelCase readers) and matches
    /// the TS product's session files and event frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_signature: Option<String>,
    /// True when the thinking content was redacted by safety filters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redacted: Option<bool>,
    #[serde(flatten)]
    pub rest: JsonMap,
}

/// Image content block (`type: "image"`); data is base64.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageContent {
    pub data: String,
    #[serde(rename = "mimeType")]
    pub mime_type: String,
    #[serde(flatten)]
    pub rest: JsonMap,
}

/// Tool call content block (`type: "toolCall"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: JsonMap,
    /// Google-specific opaque signature for reusing thought context (TS
    /// wire key `thoughtSignature`; see [`ThinkingContent`] for why the
    /// rename is camelCase).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
    #[serde(flatten)]
    pub rest: JsonMap,
}

/// Content blocks allowed in user and tool-result messages.
///
/// The tagged forms (`type: "text"` / `type: "image"`) are the TS wire
/// contract, but live session files also carry text blocks written without a
/// `type` tag (earlier daemon builds persisted `{"text": ...}` directly), and
/// newer builds may write block kinds this version does not model. Any block
/// that is not a well-formed known variant is preserved verbatim as
/// [`UserContentBlock::Raw`] so a session load never fails on an unknown
/// shape and every entry round-trips losslessly - the same catch-all
/// contract [`crate::session::FileEntry`] applies to whole entries.
#[derive(Debug, Clone, PartialEq)]
pub enum UserContentBlock {
    Text(TextContent),
    Image(ImageContent),
    /// Un-modeled block: a missing or unknown `type` tag, or any other JSON
    /// shape that is not a known variant. Serialized verbatim.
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

/// Serialize a known block as its flat wire object: the content fields plus
/// the `type` tag (same output as the derived `#[serde(tag = "type")]` form).
fn serialize_tagged_block<T: Serialize, S: serde::Serializer>(
    tag: &str,
    content: &T,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut value =
        serde_json::to_value(content).map_err(<S::Error as serde::ser::Error>::custom)?;
    let Some(map) = value.as_object_mut() else {
        return Err(<S::Error as serde::ser::Error>::custom(
            "content block must serialize to an object",
        ));
    };
    map.insert("type".to_string(), Value::String(tag.to_string()));
    value.serialize(serializer)
}

/// The `type` tags of the modeled user content blocks.
#[derive(Clone, Copy)]
enum UserBlockKind {
    Text,
    Image,
}

impl UserBlockKind {
    fn parse(tag: &str) -> Option<Self> {
        match tag {
            "text" => Some(Self::Text),
            "image" => Some(Self::Image),
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for UserContentBlock {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut map = match Value::deserialize(deserializer)? {
            Value::Object(map) => map,
            other => return Ok(Self::Raw(other)),
        };
        let Some(kind) = map
            .get("type")
            .and_then(Value::as_str)
            .and_then(UserBlockKind::parse)
        else {
            return Ok(Self::Raw(Value::Object(map)));
        };
        // The derived tagged form consumed the tag the same way and never
        // exposed it in the content catch-all map.
        map.remove("type");
        let payload = Value::Object(map);
        let block = match kind {
            UserBlockKind::Text => serde_json::from_value(payload).map(Self::Text),
            UserBlockKind::Image => serde_json::from_value(payload).map(Self::Image),
        };
        block.map_err(<D::Error as serde::de::Error>::custom)
    }
}

impl UserContentBlock {
    /// Text carried by this block for provider payload conversion: the modeled
    /// text, or the `text` string of an un-modeled block (live session files
    /// carry bare `{"text": ...}` blocks with no `type` tag, and a provider
    /// prompt must not silently lose them). Image blocks and raw blocks
    /// without a `text` field return `None`. TS display paths stay
    /// tag-strict ([`UserContent::text`] does not use this helper).
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(content) => Some(&*content.text),
            Self::Image(_) => None,
            Self::Raw(raw) => raw.get("text").and_then(Value::as_str),
        }
    }

    /// Base64 image data and mime type carried by this block for provider
    /// payload conversion: the modeled image, or the `data`/`mimeType`
    /// fields of an un-modeled block.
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

/// Content blocks allowed in assistant messages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AssistantContentBlock {
    Text(TextContent),
    Thinking(ThinkingContent),
    ToolCall(ToolCall),
}

/// User/tool-result content: a plain string or a list of text/image blocks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UserContent {
    Text(String),
    Blocks(Vec<UserContentBlock>),
}

impl UserContent {
    /// Concatenated text of all text blocks (string content is returned as-is).
    ///
    /// Tag-strict like the TS text extraction (`block.type === "text"`):
    /// un-modeled [`UserContentBlock::Raw`] blocks contribute nothing here
    /// even when they carry a bare `text` field.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            UserContent::Text(text) => text.clone(),
            UserContent::Blocks(blocks) => blocks
                .iter()
                .filter_map(|b| match b {
                    UserContentBlock::Text(t) => Some(t.text.clone()),
                    UserContentBlock::Image(_) | UserContentBlock::Raw(_) => None,
                })
                .collect::<Vec<_>>()
                .join(" "),
        }
    }
}

// ---------------------------------------------------------------------------
// Usage and stop reasons
// ---------------------------------------------------------------------------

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
    /// Sum one wire call's billed usage into this total (TS
    /// `addAssistantUsage`). Token fields saturate at `u64::MAX`: JS numbers
    /// saturate to `Infinity` rather than wrapping, and one overflowing
    /// persisted record must never panic a whole-file reader.
    pub fn add_usage(&mut self, usage: &Usage) {
        self.input = self.input.saturating_add(usage.input);
        self.output = self.output.saturating_add(usage.output);
        self.cache_read = self.cache_read.saturating_add(usage.cache_read);
        self.cache_write = self.cache_write.saturating_add(usage.cache_write);
        self.total_tokens = self.total_tokens.saturating_add(usage.total_tokens);
        let add_cost =
            |left: JsNumber, right: JsNumber| JsNumber::from(left.as_f64() + right.as_f64());
        self.cost.input = add_cost(self.cost.input, usage.cost.input);
        self.cost.output = add_cost(self.cost.output, usage.cost.output);
        self.cost.cache_read = add_cost(self.cost.cache_read, usage.cost.cache_read);
        self.cost.cache_write = add_cost(self.cost.cache_write, usage.cost.cache_write);
        self.cost.total = add_cost(self.cost.total, usage.cost.total);
    }

    /// Remove one usage block from this total, clamping every field at zero
    /// (TS `subtractAssistantUsage`: "Remove a previously added usage,
    /// clamping at zero to absorb attribution drift").
    pub fn subtract_usage(&mut self, usage: &Usage) {
        self.input = self.input.saturating_sub(usage.input);
        self.output = self.output.saturating_sub(usage.output);
        self.cache_read = self.cache_read.saturating_sub(usage.cache_read);
        self.cache_write = self.cache_write.saturating_sub(usage.cache_write);
        self.total_tokens = self.total_tokens.saturating_sub(usage.total_tokens);
        let sub_cost = |left: JsNumber, right: JsNumber| {
            JsNumber::from((left.as_f64() - right.as_f64()).max(0.0))
        };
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
    /// Terminal reason of a turn that ended in tool calls. Deserialization
    /// also accepts the raw `OpenAI` wire value `tool_calls` (TS's loader
    /// keeps any `stopReason` string, so a session file written by the TS
    /// product or a foreign tool never loses its assistant rows).
    #[serde(alias = "tool_calls")]
    ToolUse,
    Error,
    Aborted,
}

// ---------------------------------------------------------------------------
// Messages
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserMessage {
    pub content: UserContent,
    /// Unix timestamp in milliseconds.
    pub timestamp: u64,
    #[serde(flatten)]
    pub rest: JsonMap,
}

/// One redacted provider/runtime diagnostic attached to an assistant message.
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

/// Error info captured inside a diagnostic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticErrorInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
    /// TS `string | number`.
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
    /// Concrete `chunk.model` when different from the requested model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_model: Option<String>,
    /// Provider-specific response identifier, when exposed upstream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_id: Option<String>,
    /// Redacted provider/runtime diagnostics for failures and recoveries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostics: Option<Vec<AssistantMessageDiagnostic>>,
    pub usage: Usage,
    pub stop_reason: StopReason,
    /// Provider's raw stop/finish reason when it mapped to `"error"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_reason_raw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    /// Unix timestamp in milliseconds.
    pub timestamp: u64,
    /// When the stream gave its first byte, first token and last token
    /// (milliseconds after `timestamp`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<ResponseTiming>,
    #[serde(flatten)]
    pub rest: JsonMap,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResultMessage {
    pub tool_call_id: String,
    /// The tool's name. The product always writes it, but a session file
    /// from a foreign tool or an older build may omit it — the TS loader
    /// keeps such rows (an undefined name renders empty), so the field
    /// defaults instead of degrading the whole entry. An empty name is not
    /// re-serialized, keeping the round trip lossless against the source.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool_name: String,
    pub content: Vec<UserContentBlock>,
    /// Structured details for logs or UI rendering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    #[serde(rename = "isError")]
    pub is_error: bool,
    /// Unix timestamp in milliseconds.
    pub timestamp: u64,
    #[serde(flatten)]
    pub rest: JsonMap,
}

// ---------------------------------------------------------------------------
// Models
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCost {
    /// $/million tokens.
    pub input: JsNumber,
    pub output: JsNumber,
    #[serde(rename = "cacheRead")]
    pub cache_read: JsNumber,
    #[serde(rename = "cacheWrite")]
    pub cache_write: JsNumber,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelInput {
    Text,
    Image,
}
// The compatibility settings family (the OpenAI-completions compat block,
// the three format enums, the OpenAI-responses and Anthropic compat
// blocks, and ModelCompat/CompatKind) lives in the child module; every
// member keeps its pub level and the pub use re-exports keep every
// external ai:: path stable. ZERO bumps.
mod compat;
pub use compat::{
    AnthropicMessagesCompat, CacheControlFormat, CompatKind, MaxTokensField, ModelCompat,
    OpenAiCompletionsCompat, OpenAiResponsesCompat, ThinkingFormat,
};

// The routing family (the OpenRouter routing block with its sort/max-
// price/threshold types and the Vercel gateway routing) lives in the
// child module; every member keeps its pub level and the pub use
// re-exports keep every external ai:: path stable. ZERO bumps.
mod routing;
pub use routing::{
    DataCollection, NumOrString, OpenRouterMaxPrice, OpenRouterRouting, OpenRouterSort,
    OpenRouterThreshold, VercelGatewayRouting,
};
/// `skip_serializing_if` predicate for [`Model::max_tokens_explicit`]: the
/// wire/catalog JSON stays byte-identical for catalog models (the flag
/// serializes only when set).
#[allow(clippy::trivially_copy_pass_by_ref)] // serde's skip predicate ABI takes the field by reference
fn is_false(value: &bool) -> bool {
    !*value
}

/// Unified model descriptor for the model registry.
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
    /// Set when `maxTokens` came from explicit configuration rather than the
    /// model catalog (a models.json entry, a per-model override). An explicit
    /// value bypasses the 32 000 default output ceiling so a configured cap
    /// reaches the provider unchanged; catalog values stay capped.
    #[serde(default, skip_serializing_if = "is_false")]
    pub max_tokens_explicit: bool,
    /// Flagship model surfaced above non-featured models of the same provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub featured: Option<bool>,
    /// Extra request headers. Ordered (`BTreeMap`): the model serializes
    /// into wire JSON (the model catalog) and unordered iteration would
    /// leak random key order into the bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<std::collections::BTreeMap<String, String>>,
    /// Compatibility overrides; auto-detected from `baseUrl` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat: Option<ModelCompat>,
}

/// What a provider's model list at the last `eukhe model refresh` says of
/// one model for the signed-in account (wire: `offered`, `notOffered`,
/// `notRefreshed`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountOffer {
    /// The list named the model.
    Offered,
    /// The list answered without the model: the account cannot use it.
    NotOffered,
    /// No refresh has recorded the provider's list.
    #[default]
    NotRefreshed,
}

impl AccountOffer {
    /// True for [`AccountOffer::NotRefreshed`], the value the wire omits.
    #[must_use]
    pub fn is_not_refreshed(&self) -> bool {
        match self {
            Self::NotRefreshed => true,
            Self::Offered | Self::NotOffered => false,
        }
    }
}

/// One entry of the daemon's `get_model_catalog` answer: the registry
/// model plus the thinking levels and service tiers it offers. The daemon
/// reads both lists from the eukhe-ai quirks rulebook; clients show them
/// and compute no ladder or tier of their own. On the wire the lists ride
/// the model object as `thinkingLevels` (wire names, ladder order) and
/// `serviceTiers` (wire names, [`ServiceTier::ALL`] order), and `account`
/// carries the [`AccountOffer`] (absent: not refreshed, as an older daemon
/// sends it).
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

// The unit battery lives in the child module (ai::tests); its use-super
// glob resolves through this facade's bindings and re-exports.
#[cfg(test)]
mod tests;
