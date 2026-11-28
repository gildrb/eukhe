//! The `anthropic-messages` wire API: port of `api/anthropic-messages.ts`.
//!
//! Submodules: [`client`] emulates the `@anthropic-ai/sdk` request path the
//! TS module drives, [`federation`] the SDK's workload identity federation,
//! [`params`] builds the request body, [`sse`] decodes the event stream,
//! [`events`] folds stream events into the assistant message, and
//! [`client_version`] keeps the client version of subscription requests.
//!
//! eukhe additions on top of v1.0.4:
//! - explicit prompt-cache breakpoints (`TextContent::cache_breakpoint`):
//!   marked user and assistant text blocks carry `cache_control`, the
//!   optional marks share the four-mark budget, and over-marked transcripts
//!   fail before sending (see [`crate::api::cache_breakpoints`]);
//! - provider stream-failure diagnostics: failed streams carry a
//!   `provider_stream_failure` diagnostic
//!   ([`crate::utils::stream_failure::record_stream_failure`]).

mod billing;
mod client;
pub(crate) mod client_version;
mod events;
mod federation;
pub(crate) mod params;
mod sse;
pub(crate) mod tags;

use std::sync::Arc;

use eukhe_types::pi_ai::{
    AnthropicMessagesCompat, AnthropicSessionAffinityFormat, AssistantMessage,
    AssistantMessageEvent, CacheRetention, DoneReason, ErrorReason, JsonObject, JsonValue, Model,
    ModelCompat, ModelThinkingLevel, ProviderHeaders, SessionAffinityFormat, StopReason,
    ThinkingLevel, ToolChoice, TranscriptContext, Usage,
};
use serde::Deserialize;

use self::client::{ClientAuth, SdkClient};
pub use self::client_version::ClientVersion;
use self::client_version::Refusal;
use self::federation::{get_anthropic_federation, has_request_auth, AnthropicFederationConfig};
use super::ProviderStreams;
use crate::api::cache_breakpoints::excess_breakpoints_error;
use crate::api::github_copilot_headers::{build_copilot_dynamic_headers, has_copilot_vision_input};
use crate::api::simple_options::{adjust_max_tokens_for_thinking, build_base_options};
use crate::models::{adaptive_thinking, thinking_level_map};
use crate::types::{FetchFunction, ProviderStreamOptions, SimpleStreamOptions, StreamOptions};
use crate::utils::diagnostics::{ErrorObject, Thrown};
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::now_ms;
use crate::utils::pi_user_agent::get_pi_user_agent;
use crate::utils::stream_failure::record_stream_failure;
use crate::utils::transcript::{get_current_tools, resolve_transcript};

/// The Claude Code identity system block required with OAuth tokens.
const CLAUDE_CODE_SYSTEM_PROMPT: &str = "You are Claude Code, Anthropic's official CLI for Claude.";

/// TS `AnthropicEffort` (`"low" | "medium" | "high" | "xhigh" | "max"`).
/// Kept as the wire string: TS casts `thinkingLevelMap` values to it unchecked.
pub type AnthropicEffort = String;

/// TS `AnthropicThinkingDisplay` (`"summarized" | "omitted"`), as the wire string.
pub type AnthropicThinkingDisplay = String;

/// TS `AnthropicOptions.toolChoice`: `"auto" | "any" | "none" | { type: "tool", name }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnthropicToolChoice {
    Auto,
    Any,
    None,
    /// `{ type: "tool", name }`: force a specific tool.
    Tool {
        name: String,
    },
}

/// Construction options of an [`AnthropicClient`] (the SDK constructor
/// options pi passes).
#[derive(Clone, Default)]
pub struct AnthropicClientOptions {
    pub base_url: String,
    /// Sent as `X-Api-Key`.
    pub api_key: Option<String>,
    /// Sent as `Authorization: Bearer`.
    pub auth_token: Option<String>,
    pub default_headers: ProviderHeaders,
    pub fetch: Option<FetchFunction>,
}

/// A pre-built client (TS `AnthropicOptions.client`): skips internal client
/// construction, e.g. to target another host sharing the Messages API.
#[derive(Clone)]
pub struct AnthropicClient {
    inner: SdkClient,
}

impl AnthropicClient {
    /// TS `new Anthropic(options)`.
    #[must_use]
    pub fn new(options: AnthropicClientOptions) -> Self {
        Self {
            inner: SdkClient {
                base_url: options.base_url,
                auth: ClientAuth::Static {
                    api_key: options.api_key,
                    auth_token: options.auth_token,
                },
                default_headers: options.default_headers,
                fetch: options.fetch,
            },
        }
    }
}

impl std::fmt::Debug for AnthropicClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AnthropicClient")
            .field("base_url", &self.inner.base_url)
            .finish_non_exhaustive()
    }
}

/// TS `AnthropicOptions`: the shared stream options plus the API-specific
/// keys (`extra` keys `thinkingEnabled`, `thinkingBudgetTokens`, `effort`,
/// `thinkingDisplay`, `interleavedThinking`, `toolChoice`).
#[derive(Debug, Clone, Default)]
pub struct AnthropicOptions {
    pub stream: StreamOptions,
    /// Enable extended thinking (adaptive or budget-based by model).
    pub thinking_enabled: Option<bool>,
    /// Token budget for budget-based thinking. Default 1024.
    pub thinking_budget_tokens: Option<u64>,
    /// Effort level for adaptive thinking models.
    pub effort: Option<AnthropicEffort>,
    /// How thinking content is returned. Default `"summarized"`.
    pub thinking_display: Option<AnthropicThinkingDisplay>,
    /// Request the interleaved thinking beta on non-adaptive models. Default true.
    pub interleaved_thinking: Option<bool>,
    pub tool_choice: Option<AnthropicToolChoice>,
    /// Pre-built client; skips internal client construction.
    pub client: Option<AnthropicClient>,
    /// The client version subscription (OAuth) requests send; the requests
    /// of one provider share it ([`streams_sharing`]).
    pub client_version: ClientVersion,
}

/// The `extra` keys of [`ProviderStreamOptions`] this API reads.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ExtraOptions {
    thinking_enabled: Option<bool>,
    thinking_budget_tokens: Option<u64>,
    effort: Option<String>,
    thinking_display: Option<String>,
    interleaved_thinking: Option<bool>,
    tool_choice: Option<JsonValue>,
}

/// Invalid API-specific options.
#[derive(Debug, Clone, thiserror::Error)]
#[error("Invalid anthropic-messages options: {0}")]
pub struct InvalidAnthropicOptions(String);

fn parse_tool_choice(value: &JsonValue) -> Result<AnthropicToolChoice, InvalidAnthropicOptions> {
    match value {
        JsonValue::String(choice) => match choice.as_str() {
            "auto" => Ok(AnthropicToolChoice::Auto),
            "any" => Ok(AnthropicToolChoice::Any),
            "none" => Ok(AnthropicToolChoice::None),
            other => Err(InvalidAnthropicOptions(format!(
                "unknown toolChoice \"{other}\""
            ))),
        },
        other => match (
            other.get("type").and_then(JsonValue::as_str),
            other.get("name").and_then(JsonValue::as_str),
        ) {
            (Some("tool"), Some(name)) => Ok(AnthropicToolChoice::Tool {
                name: name.to_owned(),
            }),
            _ => Err(InvalidAnthropicOptions(format!(
                "toolChoice must be \"auto\", \"any\", \"none\", or {{ type: \"tool\", name }}, got {other}"
            ))),
        },
    }
}

impl AnthropicOptions {
    /// Read the API-specific keys from [`ProviderStreamOptions::extra`].
    ///
    /// # Errors
    ///
    /// A known key holding a value of the wrong type.
    pub fn from_provider_options(
        options: ProviderStreamOptions,
    ) -> Result<Self, InvalidAnthropicOptions> {
        let extra: ExtraOptions = serde_json::from_value(JsonValue::Object(options.extra))
            .map_err(|error| InvalidAnthropicOptions(error.to_string()))?;
        Ok(Self {
            stream: options.stream,
            thinking_enabled: extra.thinking_enabled,
            thinking_budget_tokens: extra.thinking_budget_tokens,
            effort: extra.effort,
            thinking_display: extra.thinking_display,
            interleaved_thinking: extra.interleaved_thinking,
            tool_choice: extra
                .tool_choice
                .filter(|value| !value.is_null())
                .as_ref()
                .map(parse_tool_choice)
                .transpose()?,
            client: None,
            client_version: ClientVersion::default(),
        })
    }
}

/// The model's Anthropic compat block, when it has one.
pub(crate) fn model_compat(model: &Model) -> Option<&AnthropicMessagesCompat> {
    match &model.compat {
        Some(ModelCompat::AnthropicMessages(compat)) => Some(compat),
        _ => None,
    }
}

/// TS `getAnthropicCompat`: compat flags with their defaults.
#[allow(clippy::struct_excessive_bools)] // Mirrors the TS compat object.
pub(crate) struct ResolvedCompat {
    pub(crate) supports_eager_tool_input_streaming: bool,
    pub(crate) supports_long_cache_retention: bool,
    pub(crate) send_session_affinity_headers: bool,
    pub(crate) session_affinity_format: Option<AnthropicSessionAffinityFormat>,
    pub(crate) supports_cache_control_on_tools: bool,
    pub(crate) supports_temperature: bool,
    pub(crate) allow_empty_signature: bool,
    pub(crate) supports_strict_tools: bool,
    /// The quirks rulebook's `strict_cap`: at most this many strict tools
    /// per request (Anthropic: 20).
    pub(crate) strict_cap: Option<u32>,
    pub(crate) supports_mid_convo_system_messages: bool,
    pub(crate) supports_mid_convo_tool_changes: bool,
}

/// Whether a `streamSimple` request of `model` with `reasoning` uses manual
/// extended thinking (`thinking: {type: "enabled"}`), under which Anthropic
/// rejects a forced tool choice; adaptive thinking does not.
pub(crate) fn manual_thinking(model: &Model, reasoning: Option<ThinkingLevel>) -> bool {
    model.reasoning
        && reasoning.is_some()
        && !adaptive_thinking(model)
        && !supports_mid_convo_effort(model)
}

pub(crate) fn get_anthropic_compat(model: &Model) -> ResolvedCompat {
    let quirks = crate::quirks::Quirks::of(model);
    let compat = model_compat(model);
    let flag = |get: fn(&AnthropicMessagesCompat) -> Option<bool>, default: bool| {
        compat.and_then(get).unwrap_or(default)
    };
    let detected_affinity_format =
        quirks
            .session_affinity_format()
            .and_then(|format| match format {
                SessionAffinityFormat::OpenRouter => {
                    Some(AnthropicSessionAffinityFormat::OpenRouter)
                }
                SessionAffinityFormat::OpenAI | SessionAffinityFormat::OpenAINoSession => None,
            });
    ResolvedCompat {
        supports_eager_tool_input_streaming: flag(|c| c.supports_eager_tool_input_streaming, true),
        supports_long_cache_retention: flag(|c| c.supports_long_cache_retention, true),
        send_session_affinity_headers: flag(
            |c| c.send_session_affinity_headers,
            quirks.session_affinity_headers().unwrap_or(false),
        ),
        session_affinity_format: compat
            .and_then(|c| c.session_affinity_format)
            .or(detected_affinity_format),
        supports_cache_control_on_tools: flag(|c| c.supports_cache_control_on_tools, true),
        supports_temperature: flag(|c| c.supports_temperature, true),
        allow_empty_signature: flag(|c| c.allow_empty_signature, false),
        supports_strict_tools: flag(
            |c| c.supports_strict_tools,
            quirks.strict_tools().unwrap_or(false),
        ),
        strict_cap: quirks.strict_cap(),
        supports_mid_convo_system_messages: flag(|c| c.supports_mid_convo_system_messages, false),
        supports_mid_convo_tool_changes: flag(|c| c.supports_mid_convo_tool_changes, false),
    }
}

fn supports_mid_convo_effort(model: &Model) -> bool {
    model_compat(model).and_then(|compat| compat.supports_mid_convo_effort) == Some(true)
}

/// The ladder value of a model whose `thinking.type: adaptive` tag is the
/// whole thinking control (MiniMax): no `output_config.effort` rides with
/// it (the ladder value `"adaptive"`).
pub(crate) const ADAPTIVE_TAG_EFFORT: &str = "adaptive";

/// Whether `model` takes the adaptive tag alone: an adaptive model whose
/// ladder maps every level it names to [`ADAPTIVE_TAG_EFFORT`].
fn adaptive_tag_only(model: &Model) -> bool {
    thinking_level_map(model).is_some_and(|map| {
        let mut values = map.values().flatten().peekable();
        values.peek().is_some() && values.all(|value| value == ADAPTIVE_TAG_EFFORT)
    })
}

/// Whether `model` is adaptive-only (Claude
/// Opus/Sonnet 4.6 and later, Fable/Mythos 5): adaptive thinking that an
/// omitted `thinking` field turns on, so thinking off omits it and pins
/// the lowest effort. A model of the adaptive tag alone is not.
pub(crate) fn adaptive_only_thinking(model: &Model) -> bool {
    adaptive_thinking(model) && !adaptive_tag_only(model)
}

/// TS `mergeHeaders` (`Object.assign`: case-sensitive keys, a repeated key
/// keeps its first position) after `{ "User-Agent": getPiUserAgent() }`.
fn merge_client_headers(sources: &[Option<&ProviderHeaders>]) -> ProviderHeaders {
    let mut merged = ProviderHeaders::new();
    merged.insert("User-Agent".into(), Some(get_pi_user_agent().to_owned()));
    for headers in sources.iter().flatten() {
        for (name, value) in *headers {
            merged.insert(name.clone(), value.clone());
        }
    }
    merged
}

fn to_provider_headers<'a>(
    headers: impl IntoIterator<Item = (&'a String, &'a String)>,
) -> ProviderHeaders {
    headers
        .into_iter()
        .map(|(name, value)| (name.clone(), Some(value.clone())))
        .collect()
}

fn browser_headers() -> ProviderHeaders {
    let mut headers = ProviderHeaders::new();
    headers.insert("accept".into(), Some("application/json".into()));
    headers.insert(
        "anthropic-dangerous-direct-browser-access".into(),
        Some("true".into()),
    );
    headers
}

/// TS `isOAuthToken`.
pub(crate) fn is_oauth_token(api_key: &str) -> bool {
    api_key.contains("sk-ant-oat")
}

/// Inputs of [`create_client`] (TS `createClient` parameters).
struct ClientInputs<'a> {
    api_key: Option<&'a str>,
    options_headers: Option<&'a ProviderHeaders>,
    fetch: Option<&'a FetchFunction>,
    dynamic_headers: Option<&'a ProviderHeaders>,
    session_id: Option<&'a str>,
    /// The client version a subscription (OAuth) request sends.
    client_version: &'a str,
    federation: Option<&'a AnthropicFederationConfig>,
}

/// TS `createClient`: the client and whether the key is an OAuth token.
fn create_client(model: &Model, inputs: &ClientInputs<'_>) -> (SdkClient, bool) {
    let model_headers = model.headers.as_ref().map(to_provider_headers);
    let fetch = inputs.fetch.cloned();
    if model.provider.as_str() == "github-copilot" {
        let client = SdkClient {
            base_url: model.base_url.clone(),
            auth: ClientAuth::Static {
                api_key: None,
                auth_token: inputs.api_key.map(str::to_owned),
            },
            default_headers: merge_client_headers(&[
                Some(&browser_headers()),
                model_headers.as_ref(),
                inputs.dynamic_headers,
                inputs.options_headers,
            ]),
            fetch,
        };
        return (client, false);
    }

    if let Some(api_key) = inputs.api_key.filter(|key| is_oauth_token(key)) {
        let mut identity = browser_headers();
        identity.insert(
            "user-agent".into(),
            Some(format!(
                "claude-cli/{} (external, cli)",
                inputs.client_version
            )),
        );
        identity.insert("x-app".into(), Some("cli".into()));
        if let Some(session_id) = inputs.session_id.filter(|id| !id.is_empty()) {
            identity.insert(
                "x-claude-code-session-id".into(),
                Some(session_id.to_owned()),
            );
        }
        let client = SdkClient {
            base_url: model.base_url.clone(),
            auth: ClientAuth::Static {
                api_key: None,
                auth_token: Some(api_key.to_owned()),
            },
            default_headers: merge_client_headers(&[
                Some(&identity),
                model_headers.as_ref(),
                inputs.options_headers,
            ]),
            fetch,
        };
        return (client, true);
    }

    let compat = get_anthropic_compat(model);
    let mut session_affinity = ProviderHeaders::new();
    if let Some(session_id) = inputs.session_id.filter(|id| !id.is_empty()) {
        if compat.send_session_affinity_headers {
            let header = match compat.session_affinity_format {
                Some(AnthropicSessionAffinityFormat::OpenRouter) => "x-session-id",
                None => "x-session-affinity",
            };
            session_affinity.insert(header.into(), Some(session_id.to_owned()));
        }
    }
    let default_headers = merge_client_headers(&[
        Some(&browser_headers()),
        Some(&session_affinity),
        model_headers.as_ref(),
        inputs.options_headers,
    ]);
    if let Some(federation) = inputs.federation {
        let auth = federation::federation_auth(&model.base_url, federation, inputs.fetch);
        let client = SdkClient {
            base_url: model.base_url.clone(),
            auth: ClientAuth::Federation(auth),
            default_headers,
            fetch,
        };
        return (client, false);
    }
    let client = SdkClient {
        base_url: model.base_url.clone(),
        auth: ClientAuth::Static {
            api_key: inputs.api_key.map(str::to_owned),
            auth_token: None,
        },
        default_headers,
        fetch,
    };
    (client, false)
}

/// The failure of a stream: the TS thrown error, plus the provider error
/// the eukhe stream-failure diagnostic classifies.
pub(crate) struct StreamFailure {
    pub(crate) thrown: Thrown,
    pub(crate) diagnostic: Box<crate::utils::stream_failure::ProviderError>,
}

impl StreamFailure {
    pub(crate) fn plain(thrown: Thrown) -> Self {
        let diagnostic = Box::new(crate::utils::stream_failure::ProviderError::Message(
            thrown.to_string(),
        ));
        Self { thrown, diagnostic }
    }

    pub(crate) fn message(text: impl Into<String>) -> Self {
        Self::plain(ErrorObject::new(text).thrown())
    }
}

fn empty_output(model: &Model) -> AssistantMessage {
    AssistantMessage {
        content: Vec::new(),
        api: model.api.clone(),
        provider: model.provider.clone(),
        model: model.id.as_ref().to_owned(),
        response_model: None,
        response_id: None,
        provider_thinking_level: None,
        thinking_level: None,
        diagnostics: None,
        usage: Usage::default(),
        stop_reason: StopReason::Pending,
        deferred: None,
        error_message: None,
        raw_stop_reason: None,
        end_turn: None,
        timestamp: now_ms(),
        duration_ms: None,
        timing: None,
    }
}

/// A stream that fails before the request starts.
fn error_stream(model: &Model, message: String) -> AssistantMessageEventStream {
    let mut output = empty_output(model);
    output.stop_reason = StopReason::Error;
    output.error_message = Some(message);
    let stream = AssistantMessageEventStream::new();
    stream.push(AssistantMessageEvent::Error {
        reason: ErrorReason::Error,
        error: output.clone(),
    });
    stream.end(Some(output));
    stream
}

/// TS `stream` with [`ProviderStreamOptions`]: API-specific keys come from
/// `extra`.
#[must_use]
pub fn stream(
    model: &Model,
    context: &TranscriptContext,
    options: ProviderStreamOptions,
) -> AssistantMessageEventStream {
    stream_sharing(model, context, options, &ClientVersion::default())
}

/// [`stream`] sending `client_version` with a subscription token.
fn stream_sharing(
    model: &Model,
    context: &TranscriptContext,
    options: ProviderStreamOptions,
    client_version: &ClientVersion,
) -> AssistantMessageEventStream {
    match AnthropicOptions::from_provider_options(options) {
        Ok(options) => stream_anthropic(
            model,
            context,
            AnthropicOptions {
                client_version: client_version.clone(),
                ..options
            },
        ),
        Err(error) => error_stream(model, error.to_string()),
    }
}

/// TS `stream` with typed [`AnthropicOptions`]. Must be called inside a
/// tokio runtime.
#[must_use]
pub fn stream_anthropic(
    model: &Model,
    context: &TranscriptContext,
    options: AnthropicOptions,
) -> AssistantMessageEventStream {
    if let Some(error) = excess_breakpoints_error(model, context.messages()) {
        return error;
    }
    let stream = AssistantMessageEventStream::new();
    let normalized = resolve_transcript(
        context.clone(),
        Some(get_anthropic_compat(model).supports_mid_convo_system_messages),
    );
    let model = model.clone();
    let target = stream.clone();
    tokio::spawn(async move {
        let mut output = empty_output(&model);
        let result = run(&model, &normalized, &options, &mut output, &target).await;
        let signal = options.stream.request.signal.as_ref();
        match result {
            Ok(()) => {
                let reason = match output.stop_reason {
                    StopReason::Length => DoneReason::Length,
                    StopReason::ToolUse => DoneReason::ToolUse,
                    StopReason::Deferred => DoneReason::Deferred,
                    StopReason::Stop
                    | StopReason::Pending
                    | StopReason::Error
                    | StopReason::Aborted => DoneReason::Stop,
                };
                target.push(AssistantMessageEvent::Done {
                    reason,
                    message: output.clone(),
                });
                target.end(Some(output));
            }
            Err(failure) => {
                let aborted = signal.is_some_and(eukhe_chord::context::AbortSignal::aborted);
                output.stop_reason = if aborted {
                    StopReason::Aborted
                } else {
                    StopReason::Error
                };
                output.error_message = Some(failure.thrown.to_string());
                let diagnostic = if aborted {
                    crate::utils::stream_failure::ProviderError::Aborted
                } else {
                    *failure.diagnostic
                };
                record_stream_failure(
                    (model.provider.as_str(), &model.id, model.api.as_str()),
                    &mut output,
                    &diagnostic,
                );
                target.push(AssistantMessageEvent::Error {
                    reason: if aborted {
                        ErrorReason::Aborted
                    } else {
                        ErrorReason::Error
                    },
                    error: output.clone(),
                });
                target.end(Some(output));
            }
        }
    });
    stream
}

/// The request and stream loop of TS `stream`. A subscription request the
/// provider refuses for its client version sends again with the version the
/// refusal names, once per newer version ([`client_version::refusal`]), and
/// the provider's [`ClientVersion`] keeps it for its later requests.
async fn run(
    model: &Model,
    context: &TranscriptContext,
    options: &AnthropicOptions,
    output: &mut AssistantMessage,
    stream: &AssistantMessageEventStream,
) -> Result<(), StreamFailure> {
    let request = &options.stream.request;
    let mut version = options.client_version.current();
    let (response, is_oauth) = loop {
        let (client, is_oauth) = request_client(model, context, options, &version)?;
        let params = request_params(model, context, is_oauth, &version, options, output).await?;
        let failure = match events::send_with_retries(&client, params, options).await {
            Ok(response) => break (response, is_oauth),
            Err(failure) => failure,
        };
        if !is_oauth {
            return Err(failure);
        }
        let detail = failure.thrown.to_string();
        match client_version::refusal(&detail, &version) {
            Refusal::Other => return Err(failure),
            Refusal::Retry { required } => {
                tracing::warn!(
                    model = %model.id,
                    sent = %version,
                    required = %required,
                    "client version refused: sending again with the required version"
                );
                options.client_version.learn(&required);
                version = required;
            }
            Refusal::Final { required } => {
                return Err(StreamFailure {
                    thrown: ErrorObject::new(client_version::refusal_message(
                        &version,
                        required.as_deref(),
                        &detail,
                    ))
                    .thrown(),
                    diagnostic: failure.diagnostic,
                });
            }
        }
    };
    if let Some(token) = request.api_key.as_deref().filter(|_| is_oauth) {
        crate::quota::record_anthropic_headers(model.provider.as_str(), token, response.headers());
    }
    if let Some(on_response) = &request.on_response {
        on_response(
            crate::types::ProviderResponse {
                status: response.status().as_u16(),
                headers: crate::utils::headers::headers_to_record(response.headers()),
            },
            model,
        )
        .await
        .map_err(StreamFailure::plain)?;
    }
    stream.push_partial(output, |partial| AssistantMessageEvent::Start { partial });
    let current_tools = get_current_tools(context.messages());
    events::consume(
        model,
        response,
        options,
        is_oauth,
        &current_tools,
        output,
        stream,
    )
    .await
}

/// The SDK client of one send, and whether it sends a subscription (OAuth)
/// token (with `version` as its client version).
fn request_client(
    model: &Model,
    context: &TranscriptContext,
    options: &AnthropicOptions,
    version: &str,
) -> Result<(SdkClient, bool), StreamFailure> {
    if let Some(client) = &options.client {
        return Ok((client.inner.clone(), false));
    }
    let request = &options.stream.request;
    let api_key = request.api_key.as_deref();
    let federation = get_anthropic_federation(
        model,
        api_key,
        request.headers.as_ref(),
        request.env.as_ref(),
    );
    if federation.is_none() && !has_request_auth(api_key, request.headers.as_ref()) {
        return Err(StreamFailure::message(format!(
            "No API key for provider: {}",
            model.provider
        )));
    }
    let copilot_headers = (model.provider.as_str() == "github-copilot").then(|| {
        let has_images = has_copilot_vision_input(context.messages());
        to_provider_headers(&build_copilot_dynamic_headers(
            context.messages(),
            has_images,
        ))
    });
    let cache_retention =
        params::resolve_cache_retention(options.stream.cache_retention, request.env.as_ref());
    let cache_session_id = if cache_retention == CacheRetention::None {
        None
    } else {
        options.stream.session_id.as_deref()
    };
    Ok(create_client(
        model,
        &ClientInputs {
            api_key,
            options_headers: request.headers.as_ref(),
            fetch: request.fetch.as_ref(),
            dynamic_headers: copilot_headers.as_ref(),
            session_id: cache_session_id,
            client_version: version,
            federation: federation.as_ref(),
        },
    ))
}

/// The body of one send (after the caller's `on_payload`). Records in
/// `output` the effort controls it leaves in force before `on_payload`
/// runs, so a request `on_payload` stops still carries them.
async fn request_params(
    model: &Model,
    context: &TranscriptContext,
    is_oauth: bool,
    version: &str,
    options: &AnthropicOptions,
    output: &mut AssistantMessage,
) -> Result<JsonObject, StreamFailure> {
    let (mut params, recorded_effort) =
        params::build_params(model, context.messages(), is_oauth, version, options)
            .map_err(StreamFailure::plain)?;
    // The effort controls this request leaves in force, replayed by the next.
    output.provider_thinking_level = recorded_effort;
    if let Some(on_payload) = &options.stream.request.on_payload {
        let next = on_payload(JsonValue::Object(params.clone()), model)
            .await
            .map_err(StreamFailure::plain)?;
        if let Some(next) = next {
            // TS `{ ...nextParams, stream: true }`.
            params = match next {
                JsonValue::Object(object) => object,
                _ => JsonObject::new(),
            };
            params.insert("stream".into(), true.into());
        }
    }
    Ok(params)
}

/// TS `mapThinkingLevelToEffort`.
fn map_thinking_level_to_effort(model: &Model, level: ThinkingLevel) -> AnthropicEffort {
    if let Some(Some(mapped)) =
        thinking_level_map(model).and_then(|map| map.get(&ModelThinkingLevel::from(level)))
    {
        return mapped.clone();
    }
    match level {
        ThinkingLevel::Minimal | ThinkingLevel::Low => "low",
        ThinkingLevel::Medium => "medium",
        ThinkingLevel::High | ThinkingLevel::Xhigh | ThinkingLevel::Max => "high",
    }
    .to_owned()
}

/// TS `streamSimple`. TS throws the missing-key error synchronously; here
/// it terminates the returned stream.
#[must_use]
pub fn stream_simple(
    model: &Model,
    context: &TranscriptContext,
    options: &SimpleStreamOptions,
) -> AssistantMessageEventStream {
    stream_simple_sharing(model, context, options, &ClientVersion::default())
}

/// [`stream_simple`] sending `client_version` with a subscription token.
fn stream_simple_sharing(
    model: &Model,
    context: &TranscriptContext,
    options: &SimpleStreamOptions,
    client_version: &ClientVersion,
) -> AssistantMessageEventStream {
    let request = &options.stream.request;
    if get_anthropic_federation(
        model,
        request.api_key.as_deref(),
        request.headers.as_ref(),
        request.env.as_ref(),
    )
    .is_none()
        && !has_request_auth(request.api_key.as_deref(), request.headers.as_ref())
    {
        return error_stream(
            model,
            format!("No API key for provider: {}", model.provider),
        );
    }

    let base = build_base_options(model, context, Some(options), request.api_key.as_deref());
    // Anthropic rejects a forced tool choice (`any`, `tool`) under manual
    // extended thinking (`thinking: {type: "enabled"}`), so such a request
    // omits it, with a warning; adaptive thinking accepts it.
    let manual = manual_thinking(model, options.reasoning);
    let tool_choice = options
        .tool_choice
        .as_ref()
        .and_then(|choice| match choice {
            ToolChoice::Auto => Some(AnthropicToolChoice::Auto),
            ToolChoice::None => Some(AnthropicToolChoice::None),
            ToolChoice::Required | ToolChoice::Tool(_) if manual => {
                tracing::warn!(
                    model = %model.id,
                    "manual extended thinking rejects a forced tool choice: the request omits it"
                );
                None
            }
            ToolChoice::Required => Some(AnthropicToolChoice::Any),
            ToolChoice::Tool(name) => Some(AnthropicToolChoice::Tool { name: name.clone() }),
        });
    let Some(reasoning) = options.reasoning else {
        return stream_anthropic(
            model,
            context,
            AnthropicOptions {
                stream: base,
                thinking_enabled: Some(false),
                tool_choice,
                client_version: client_version.clone(),
                ..AnthropicOptions::default()
            },
        );
    };

    if adaptive_thinking(model) {
        let effort = map_thinking_level_to_effort(model, reasoning);
        return stream_anthropic(
            model,
            context,
            AnthropicOptions {
                stream: base,
                thinking_enabled: Some(true),
                effort: Some(effort),
                tool_choice,
                client_version: client_version.clone(),
                ..AnthropicOptions::default()
            },
        );
    }

    // Thinking on top of the caller's answer cap (`None`: the catalog's
    // max), through the one output cap rule, the answer's room kept; no
    // room to think leaves thinking off.
    let adjusted = adjust_max_tokens_for_thinking(
        model,
        context,
        options.stream.max_tokens,
        reasoning,
        options.thinking_budgets.as_ref(),
    );
    stream_anthropic(
        model,
        context,
        AnthropicOptions {
            stream: StreamOptions {
                max_tokens: Some(adjusted.max_tokens),
                ..base
            },
            thinking_enabled: Some(adjusted.thinking_budget > 0),
            thinking_budget_tokens: Some(adjusted.thinking_budget),
            // Sent beside the budget only by a budget-effort model (the
            // rulebook's `budget_effort`).
            effort: Some(map_thinking_level_to_effort(model, reasoning)),
            tool_choice,
            client_version: client_version.clone(),
            ..AnthropicOptions::default()
        },
    )
}

/// The `anthropic-messages` module (no deferred responses), its requests
/// sharing a fresh [`ClientVersion`].
#[must_use]
pub fn streams() -> ProviderStreams {
    streams_sharing(ClientVersion::default())
}

/// The `anthropic-messages` module whose subscription requests share
/// `client_version`: a version one refused request learns, the later ones
/// send.
#[must_use]
pub fn streams_sharing(client_version: ClientVersion) -> ProviderStreams {
    let simple_version = client_version.clone();
    ProviderStreams {
        stream: Arc::new(move |model, context, options| {
            stream_sharing(model, context, options, &client_version)
        }),
        stream_simple: Arc::new(move |model, context, options| {
            stream_simple_sharing(model, context, &options, &simple_version)
        }),
        fetch_deferred: None,
        cancel_deferred: None,
    }
}
