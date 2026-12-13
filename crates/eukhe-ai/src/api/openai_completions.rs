//! `OpenAI` Chat Completions wire API (`openai-completions`). Port of
//! `api/openai-completions.ts`.
//!
//! API-specific stream options arrive in [`ProviderStreamOptions::extra`]
//! under their TS names: `toolChoice`, `reasoningEffort`, `thinkingBudgets`
//! (see [`OpenAICompletionsOptions`]).
//!
//! eukhe additions on top of v1.0.4: explicit prompt-cache breakpoints on
//! marked user text blocks under the Anthropic cache-control format with the
//! four-mark budget, the `service_tier` request field and response-tier
//! pricing, and the `provider_stream_failure` diagnostic on failed streams.

pub(crate) mod compat;
pub(crate) mod convert;
mod params;
mod streaming;
mod tags;
#[cfg(test)]
mod tests;

use futures::StreamExt;
use serde::de::DeserializeOwned;

use self::compat::{get_compat, ResolvedCompat};
use self::params::build_params;
use self::streaming::StreamState;
use super::cache_breakpoints::excess_breakpoints_error;
use super::constrained_sampling::create_grammar_tool_input_properties;
use super::openai_responses::get_client_api_key;
use super::openai_sdk::{stream_failure_of, ChatEndpoint};
use super::simple_options::build_base_options;
use super::ProviderStreams;
use crate::models::{apply_service_tier_pricing, clamp_thinking_level};
use crate::types::{
    AssistantMessage, CacheControlFormat, CacheRetention, JsonValue, Model, ModelThinkingLevel,
    ProviderStreamOptions, SimpleStreamOptions, StopReason, StreamOptions, ThinkingBudgets,
    ThinkingLevel, ToolChoice, TranscriptContext,
};
use crate::utils::diagnostics::{ErrorObject, SdkValue, Thrown};
use crate::utils::error_body::{format_provider_error, normalize_provider_error};
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::js::{js_to_string, js_truthy};
use crate::utils::stream_failure::{
    stream_drop_failure, OpenStreamBlock, ProviderError, StreamFailureError,
};
use crate::utils::transcript::{get_declared_tools, resolve_transcript};

/// TS `OpenAICompletionsOptions`: the shared stream options plus the
/// completions-specific fields.
#[derive(Debug, Clone, Default)]
pub struct OpenAICompletionsOptions {
    pub stream: StreamOptions,
    /// `ChatCompletionToolChoiceOption`: `"auto"`, `"none"`, `"required"`, or
    /// `{ type: "function", function: { name } }`.
    pub tool_choice: Option<JsonValue>,
    pub reasoning_effort: Option<ThinkingLevel>,
    /// `disableReasoning`: the caller turned reasoning off
    /// ([`SimpleStreamOptions::disable_reasoning`]).
    pub disable_reasoning: bool,
    /// Token budgets per thinking level. Used with
    /// `compat.thinkingTokenBudgetField`/`supportsThinkingTokenBudget` or a
    /// `{ "$var": "thinking.budget" }` chat-template value.
    pub thinking_budgets: Option<ThinkingBudgets>,
}

/// An invalid API-specific option in [`ProviderStreamOptions::extra`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Invalid openai-completions option \"{key}\": {message}")]
pub struct InvalidOptionError {
    pub key: String,
    pub message: String,
}

fn extra_option<T: DeserializeOwned>(
    options: &ProviderStreamOptions,
    key: &str,
) -> Result<Option<T>, InvalidOptionError> {
    match options.extra.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(value) => serde_json::from_value(value.clone())
            .map(Some)
            .map_err(|error| InvalidOptionError {
                key: key.to_owned(),
                message: error.to_string(),
            }),
    }
}

impl OpenAICompletionsOptions {
    /// Read the completions keys from `options.extra`.
    ///
    /// # Errors
    ///
    /// A present key whose value has the wrong shape.
    pub fn from_provider_options(
        options: ProviderStreamOptions,
    ) -> Result<Self, InvalidOptionError> {
        let tool_choice = options.extra.get("toolChoice").cloned();
        let reasoning_effort = extra_option(&options, "reasoningEffort")?;
        let thinking_budgets = extra_option(&options, "thinkingBudgets")?;
        let disable_reasoning = extra_option(&options, "disableReasoning")?.unwrap_or(false);
        Ok(Self {
            stream: options.stream,
            tool_choice,
            reasoning_effort,
            disable_reasoning,
            thinking_budgets,
        })
    }
}

/// TS `stream` with typed options.
///
/// Must be called inside a tokio runtime.
#[must_use]
pub fn stream_with_options(
    model: &Model,
    context: &TranscriptContext,
    options: OpenAICompletionsOptions,
) -> AssistantMessageEventStream {
    let compat = get_compat(model);
    // eukhe addition: too many explicit cache breakpoints fail before the request is built.
    if compat.cache_control_format == Some(CacheControlFormat::Anthropic) {
        if let Some(error) = excess_breakpoints_error(model, context.messages()) {
            return error;
        }
    }
    let stream = AssistantMessageEventStream::new();
    let normalized_context =
        resolve_transcript(context.clone(), compat.supports_mid_convo_system_messages);
    let model = model.clone();
    let target = stream.clone();
    tokio::spawn(async move {
        run(&model, &normalized_context, &options, &compat, &target).await;
    });
    stream
}

/// The failure a run ends with: the thrown error plus the classification
/// the eukhe stream-failure diagnostic records.
struct RunError {
    error: Thrown,
    /// eukhe addition: set when the stream ended without its stop signal.
    stream_drop: Option<OpenStreamBlock>,
}

impl From<Thrown> for RunError {
    fn from(error: Thrown) -> Self {
        Self {
            error,
            stream_drop: None,
        }
    }
}

fn error_message(message: &str) -> Thrown {
    ErrorObject::new(message).thrown()
}

async fn run(
    model: &Model,
    context: &TranscriptContext,
    options: &OpenAICompletionsOptions,
    compat: &ResolvedCompat,
    stream: &AssistantMessageEventStream,
) {
    let request = &options.stream.request;
    let setup = get_client_api_key(
        model.provider.as_str(),
        request.api_key.as_deref(),
        request.headers.as_ref(),
    )
    .and_then(|api_key| {
        create_grammar_tool_input_properties(
            Some(&get_declared_tools(context.messages())),
            compat.supports_openai_grammar_tools,
        )
        .map(|properties| (api_key, properties))
        .map_err(Thrown::from)
    });
    let (api_key, grammar_tool_input_properties) = match setup {
        Ok(setup) => setup,
        Err(error) => {
            let output = crate::api::pending_message(model, model.api.clone());
            let failure = classify_failure(options, &output, &error.into());
            stream.settle(
                model,
                model.api.as_str(),
                output,
                Err(failure),
                super::StreamEnd::WithResult,
            );
            return;
        }
    };
    let mut state = StreamState::new(
        crate::api::pending_message(model, model.api.clone()),
        stream,
        model,
        &grammar_tool_input_properties,
    );
    let result = run_stream(
        model,
        context,
        options,
        compat,
        api_key,
        &grammar_tool_input_properties,
        &mut state,
    )
    .await;
    let result = result
        .map_err(|error| {
            state.apply_streamed_reasoning_details();
            classify_failure(options, &state.output, &error)
        })
        .map(|()| super::done_reason(state.output.stop_reason));
    stream.settle(
        model,
        model.api.as_str(),
        state.output,
        result,
        super::StreamEnd::WithResult,
    );
}

/// Provider-specific message and diagnostics of the TS `catch` block.
fn classify_failure(
    options: &OpenAICompletionsOptions,
    output: &AssistantMessage,
    run_error: &RunError,
) -> super::RequestFailure {
    let error = &run_error.error;
    let aborted = options.stream.request.aborted();
    let mut message = format_provider_error(&normalize_provider_error(error), None);
    // Some providers via OpenRouter give additional information in this
    // field; append it only when the normalized message lacks it.
    if let Some(raw) = raw_error_metadata(error) {
        if !message.contains(&raw) {
            message.push('\n');
            message.push_str(&raw);
        }
    }
    super::RequestFailure::new(aborted, message, |message| {
        if let Some(open_block) = run_error.stream_drop {
            return ProviderError::StreamFailure(StreamFailureError {
                message: message.to_owned(),
                info: stream_drop_failure(open_block).info,
            });
        }
        // A provider error stop such as `content_filter` classifies by its raw stop reason.
        let error_stop = output
            .raw_stop_reason
            .as_deref()
            .filter(|reason| streaming::map_stop_reason(reason).0 == StopReason::Error);
        stream_failure_of(error, error_stop, None)
    })
}

/// `error?.error?.metadata?.raw` when truthy, as `String(raw)`.
fn raw_error_metadata(error: &Thrown) -> Option<String> {
    let object = error.downcast_ref::<ErrorObject>()?;
    let Some(SdkValue::Json(body)) = &object.error else {
        return None;
    };
    let raw = body.get("metadata")?.get("raw")?;
    js_truthy(raw).then(|| js_to_string(raw))
}

/// The block a dropped stream was inside when it ended.
fn open_stream_block(output: &AssistantMessage) -> OpenStreamBlock {
    use crate::types::AssistantContentBlock;
    match output.content.last() {
        Some(AssistantContentBlock::Thinking(_)) => OpenStreamBlock::Thinking,
        Some(AssistantContentBlock::Text(_)) => OpenStreamBlock::Text,
        Some(AssistantContentBlock::ToolCall(_)) => OpenStreamBlock::ToolCall,
        None => OpenStreamBlock::None,
    }
}

async fn run_stream(
    model: &Model,
    context: &TranscriptContext,
    options: &OpenAICompletionsOptions,
    compat: &ResolvedCompat,
    api_key: String,
    grammar_tool_input_properties: &crate::types::IndexMap<String, String>,
    state: &mut StreamState<'_>,
) -> Result<(), RunError> {
    let stream_options = &options.stream;
    let request = &stream_options.request;
    let cache_retention =
        super::resolve_cache_retention(stream_options.cache_retention, request.env.as_ref());
    let session = stream_options
        .session_id
        .as_deref()
        .filter(|_| cache_retention != CacheRetention::None && compat.send_session_affinity_headers)
        .map(|id| (id, compat.session_affinity_format));
    let client = ChatEndpoint::Completions.client(model, context, api_key, request, session);
    let params = JsonValue::Object(build_params(
        model,
        context,
        options,
        compat,
        cache_retention,
        grammar_tool_input_properties,
    )?);
    let response = ChatEndpoint::Completions
        .send(&client, model, request, params)
        .await?;
    request
        .notify_response(model, response.status, &response.headers)
        .await?;
    state.push_start();

    let mut events = response.events;
    while let Some(chunk) = events.next().await {
        let chunk = chunk?;
        if let Some(on_event) = &stream_options.on_provider_stream_event {
            on_event(&chunk, model).await?;
        }
        state.handle_chunk(&chunk)?;
    }

    // eukhe addition: the rulebook's `service_tier_prices` table prices the
    // service tier that the response names (gateways price tiers per
    // endpoint, so only the providers that the table names change the cost).
    if let Some(service_tier) = &state.response_service_tier {
        apply_service_tier_pricing(model, &mut state.output.usage, service_tier);
    }

    state.finish_blocks()?;
    if request.aborted() || state.output.stop_reason == StopReason::Aborted {
        return Err(error_message("Request was aborted").into());
    }
    if !state.has_finish_reason && !compat.supports_finish_reason {
        state.output.stop_reason = if state
            .output
            .content
            .iter()
            .any(|block| matches!(block, crate::types::AssistantContentBlock::ToolCall(_)))
        {
            StopReason::ToolUse
        } else {
            StopReason::Stop
        };
    }
    if state.output.stop_reason == StopReason::Error {
        let message = state
            .output
            .error_message
            .clone()
            .filter(|message| !message.is_empty())
            .unwrap_or_else(|| "Provider returned an error stop reason".to_owned());
        return Err(error_message(&message).into());
    }
    if (compat.supports_finish_reason && !state.has_finish_reason)
        || state.output.stop_reason == StopReason::Pending
    {
        return Err(RunError {
            error: error_message("Stream ended without finish_reason"),
            stream_drop: Some(open_stream_block(&state.output)),
        });
    }
    Ok(())
}

/// TS `stream`: options in `extra` (`toolChoice`, `reasoningEffort`,
/// `thinkingBudgets`).
///
/// Must be called inside a tokio runtime.
#[must_use]
pub fn stream(
    model: &Model,
    context: &TranscriptContext,
    options: ProviderStreamOptions,
) -> AssistantMessageEventStream {
    match OpenAICompletionsOptions::from_provider_options(options) {
        Ok(options) => stream_with_options(model, context, options),
        Err(error) => {
            let stream = AssistantMessageEventStream::new();
            let output = crate::api::pending_message(model, model.api.clone());
            let failure = classify_failure(
                &OpenAICompletionsOptions::default(),
                &output,
                &crate::utils::diagnostics::thrown(error).into(),
            );
            stream.settle(
                model,
                model.api.as_str(),
                output,
                Err(failure),
                super::StreamEnd::WithResult,
            );
            stream
        }
    }
}

/// TS `streamSimple`: provider-neutral options mapped onto
/// [`OpenAICompletionsOptions`].
///
/// TS throws synchronously when no API key is available; here the same
/// error ends the returned stream (the `stream` call reports it).
///
/// Must be called inside a tokio runtime.
#[must_use]
pub fn stream_simple(
    model: &Model,
    context: &TranscriptContext,
    options: SimpleStreamOptions,
) -> AssistantMessageEventStream {
    let api_key = options.stream.request.api_key.clone();
    let base = build_base_options(model, context, Some(&options), api_key.as_deref());
    let reasoning_effort = options
        .reasoning
        .map(|reasoning| clamp_thinking_level(model, reasoning.into()))
        .and_then(ModelThinkingLevel::reasoning);
    stream_with_options(
        model,
        context,
        OpenAICompletionsOptions {
            stream: base,
            tool_choice: options.tool_choice.map(|choice| match choice {
                ToolChoice::Auto => JsonValue::String("auto".to_owned()),
                ToolChoice::None => JsonValue::String("none".to_owned()),
                ToolChoice::Required => JsonValue::String("required".to_owned()),
                ToolChoice::Tool(name) => {
                    serde_json::json!({ "type": "function", "function": { "name": name } })
                }
            }),
            reasoning_effort,
            disable_reasoning: options.disable_reasoning,
            thinking_budgets: options.thinking_budgets,
        },
    )
}

/// The `openai-completions` module: TS `{ stream, streamSimple }`.
#[must_use]
pub fn streams() -> ProviderStreams {
    ProviderStreams::immediate(stream, stream_simple)
}
