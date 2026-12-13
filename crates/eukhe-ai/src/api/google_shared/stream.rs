//! `google-vertex.ts`. The two TS modules carry identical copies of
//! `buildParams` and of the `stream` body (differing only in the API id and
//! two error texts); the Rust port keeps one implementation, parameterized
//! by [`GoogleApiKind`].

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::{
    AssistantContentBlock, AssistantMessage, AssistantMessageEvent, JsonObject, JsonValue,
    KnownApi, Model, StopReason, TextContent, ThinkingContent, ToolCall, TranscriptContext, Usage,
};
use serde_json::json;

use super::genai::{GenerateContentStream, GoogleGenAi};
use super::options::GoogleRequestOptions;
use super::{
    function_calling_mode, google_tools, is_thinking_part, map_stop_reason,
    messages::convert_collapsed_messages, retain_thought_signature, retry_google_request,
    FunctionCallingConfigMode, GoogleRetryOptions, ToolSchemaField,
};
use crate::api::constrained_sampling::{StrictPlan, StrictSupport};
use crate::models::calculate_cost;
use crate::utils::diagnostics::{ErrorObject, Thrown};
use crate::utils::error_body::{format_provider_error, normalize_provider_error};
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::js::{js_to_string, js_truthy, json_stringify};
use crate::utils::now_ms;
use crate::utils::sanitize_unicode::sanitize_surrogates;
use crate::utils::stream_failure::{stream_failure_from_stop_reason, ProviderError};
use crate::utils::text::get_system_message_text;
use crate::utils::transcript::{collapse_system_messages, get_initial_system_message};

/// Per-API stream metadata. Each adapter owns its tool-call ID sequence.
#[derive(Debug)]
pub(crate) struct GoogleApiKind {
    api: KnownApi,
    custom_fetch_message: &'static str,
    no_finish_reason_message: &'static str,
    tool_call_counter: AtomicU64,
}

pub(crate) static GENERATIVE_AI: GoogleApiKind = GoogleApiKind {
    api: KnownApi::GoogleGenerativeAI,
    custom_fetch_message: "Custom fetch is not supported by the Google Generative AI adapter",
    no_finish_reason_message: "Google stream ended without a finish reason",
    tool_call_counter: AtomicU64::new(0),
};

pub(crate) static VERTEX: GoogleApiKind = GoogleApiKind {
    api: KnownApi::GoogleVertex,
    custom_fetch_message: "Custom fetch is not supported by the Google Vertex adapter",
    no_finish_reason_message: "Google Vertex stream ended without a finish reason",
    tool_call_counter: AtomicU64::new(0),
};

impl GoogleApiKind {
    fn next_tool_call_number(&self) -> u64 {
        self.tool_call_counter.fetch_add(1, Ordering::Relaxed) + 1
    }
}

/// TS `buildParams(model, context, options)`: the `GenerateContentParameters`
/// handed to `onPayload` and the SDK. The TS `config.abortSignal` is not
/// part of the JSON; the signal travels to the client separately.
///
/// # Errors
///
/// Tool constrained-sampling errors, unsupported thinking-level mappings, and
/// `Request aborted` when the signal has already aborted.
pub(crate) fn build_params(
    model: &Model,
    context: &TranscriptContext,
    options: &GoogleRequestOptions,
) -> Result<JsonValue, Thrown> {
    let contents = convert_collapsed_messages(model, context);
    let initial_system_message = get_initial_system_message(context.messages());
    // The stream has already collapsed all tool additions and removals
    // into the leading system message.
    let current_tools = initial_system_message
        .and_then(|system| system.tools_added.as_deref())
        .unwrap_or_default();

    let mut config = JsonObject::new();
    if let Some(temperature) = options.stream.temperature {
        config.insert("temperature".into(), json!(temperature));
    }
    if let Some(max_tokens) = options.stream.max_tokens {
        config.insert("maxOutputTokens".into(), json!(max_tokens));
    }

    let quirks = crate::quirks::Quirks::of(model);
    let strict_plan = StrictPlan::new(
        current_tools,
        StrictSupport {
            supported: quirks.google_validated_tools().unwrap_or(false),
            cap: quirks.strict_cap(),
        },
        None,
    )?;
    let system_instruction = initial_system_message.map_or_default(get_system_message_text);
    if !system_instruction.is_empty() {
        config.insert(
            "systemInstruction".into(),
            sanitize_surrogates(&system_instruction).into_owned().into(),
        );
    }
    if let Some((tools, any_strict)) = google_tools(
        current_tools,
        ToolSchemaField::ParametersJsonSchema,
        &strict_plan,
    )? {
        config.insert("tools".into(), JsonValue::Array(tools));
        if let Some(mode) = function_calling_mode(options.tool_choice.as_deref(), any_strict) {
            let mut calling = JsonObject::new();
            calling.insert("mode".into(), mode.as_str().into());
            if let (FunctionCallingConfigMode::Any, Some(names)) =
                (mode, options.allowed_function_names.as_ref())
            {
                calling.insert("allowedFunctionNames".into(), json!(names));
            }
            config.insert(
                "toolConfig".into(),
                json!({ "functionCallingConfig": calling }),
            );
        }
    }

    if let Some(thinking) = options.thinking.as_ref().filter(|_| model.reasoning) {
        config.insert("thinkingConfig".into(), thinking.config(model)?);
    }

    if options.signal().is_some_and(AbortSignal::aborted) {
        return Err(ErrorObject::new("Request aborted").thrown());
    }

    Ok(json!({
        "model": model.id,
        "contents": contents,
        "config": JsonValue::Object(config),
    }))
}

/// A failure of the stream body: a thrown error, or an error finish reason
/// (kept apart for the eukhe stream-failure diagnostic).
enum StreamError {
    Thrown(Thrown),
    FinishReason { error: Thrown, raw: Option<String> },
}

impl From<Thrown> for StreamError {
    fn from(error: Thrown) -> Self {
        Self::Thrown(error)
    }
}

/// TS `stream(model, context, options)` of both Google modules.
/// `create_client` creates the SDK client for a request (TS `createClient...`).
pub(crate) fn run_google_stream(
    kind: &'static GoogleApiKind,
    model: &Model,
    context: &TranscriptContext,
    options: Result<GoogleRequestOptions, Thrown>,
    create_client: impl FnOnce(&Model, &GoogleRequestOptions) -> Result<GoogleGenAi, Thrown>
        + Send
        + 'static,
) -> AssistantMessageEventStream {
    let stream = AssistantMessageEventStream::new();
    let normalized_context = collapse_system_messages(context.clone());
    let model = model.clone();
    let events = stream.clone();
    tokio::spawn(async move {
        let mut output = crate::api::pending_message(&model, kind.api.into());
        let signal = options
            .as_ref()
            .ok()
            .and_then(|options| options.signal().cloned());
        let result = run(
            kind,
            &model,
            &normalized_context,
            options,
            create_client,
            &mut output,
            &events,
        )
        .await
        .map(|()| crate::api::done_reason(output.stop_reason))
        .map_err(|error| {
            let aborted = signal.as_ref().is_some_and(AbortSignal::aborted);
            let thrown = match &error {
                StreamError::Thrown(error) | StreamError::FinishReason { error, .. } => error,
            };
            let message = format_provider_error(&normalize_provider_error(thrown), None);
            crate::api::RequestFailure::new(aborted, message, |_| match error {
                StreamError::Thrown(error) => provider_error_for(&error),
                StreamError::FinishReason { raw, .. } => ProviderError::StreamFailure(
                    stream_failure_from_stop_reason(raw.as_deref(), None),
                ),
            })
        });
        events.settle(
            &model,
            model.api.as_str(),
            output,
            result,
            crate::api::StreamEnd::EventOnly,
        );
    });
    stream
}

/// eukhe addition: classify a thrown stream error for the stream-failure
/// diagnostic. `ApiError`s carry the HTTP status and the JSON error body as
/// their message.
fn provider_error_for(error: &Thrown) -> ProviderError {
    if let Some(object) = error.downcast_ref::<ErrorObject>() {
        let status = object
            .status
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(JsonValue::as_u64)
            .and_then(|status| u16::try_from(status).ok());
        if let (Some(status), "ApiError") = (status, object.name.as_str()) {
            let mut provider_error =
                ProviderError::from_http_status_body(status, &object.message, HashMap::default());
            if let ProviderError::Http(http) = &mut provider_error {
                http.sdk_name = Some("ApiError".to_owned());
                http.body = None;
                http.request_id = None;
            }
            return provider_error;
        }
    }
    ProviderError::Message(error.to_string())
}

async fn run(
    kind: &GoogleApiKind,
    model: &Model,
    context: &TranscriptContext,
    options: Result<GoogleRequestOptions, Thrown>,
    create_client: impl FnOnce(&Model, &GoogleRequestOptions) -> Result<GoogleGenAi, Thrown>,
    output: &mut AssistantMessage,
    stream: &AssistantMessageEventStream,
) -> Result<(), StreamError> {
    let options = options?;
    if options.stream.request.fetch.is_some() {
        return Err(ErrorObject::new(kind.custom_fetch_message).thrown().into());
    }
    let client = create_client(model, &options)?;
    let params = build_params(model, context, &options)?;
    let params = options.stream.request.apply_payload(model, params).await?;
    let signal = options.signal();
    let retry_options = GoogleRetryOptions {
        max_retries: options.stream.request.max_retries,
        max_retry_delay_ms: options.stream.request.max_retry_delay_ms,
        signal: signal.cloned(),
    };
    let mut google_stream: GenerateContentStream = retry_google_request(
        || client.generate_content_stream(&params, signal),
        Some(&retry_options),
    )
    .await?;

    stream.push_partial(output, |partial| AssistantMessageEvent::Start { partial });
    while let Some(chunk) = google_stream.next().await? {
        if let Some(observer) = &options.stream.on_provider_stream_event {
            observer(&chunk, model).await?;
        }
        handle_chunk(kind, model, &chunk, output, stream)?;
    }
    close_block(output, stream);

    if signal.is_some_and(AbortSignal::aborted) {
        return Err(ErrorObject::new("Request was aborted").thrown().into());
    }
    match output.stop_reason {
        StopReason::Pending => Err(ErrorObject::new(kind.no_finish_reason_message)
            .thrown()
            .into()),
        StopReason::Aborted | StopReason::Error => {
            let message = output.raw_stop_reason.as_ref().map_or_else(
                || "An unknown error occurred".to_owned(),
                |raw| format!("Provider stopped with: {raw}"),
            );
            Err(StreamError::FinishReason {
                error: ErrorObject::new(message).thrown(),
                raw: output.raw_stop_reason.clone(),
            })
        }
        StopReason::Stop | StopReason::Length | StopReason::ToolUse | StopReason::Deferred => {
            Ok(())
        }
    }
}

/// The last text or thinking block stays open until a different block
/// starts or the stream ends. Tool calls emit all three events together.
fn close_block(output: &AssistantMessage, stream: &AssistantMessageEventStream) {
    match output.content.last() {
        Some(AssistantContentBlock::Text(text)) => {
            stream.push_partial(output, |partial| AssistantMessageEvent::TextEnd {
                content_index: output.content.len() - 1,
                content: text.text.to_string(),
                partial,
            });
        }
        Some(AssistantContentBlock::Thinking(thinking)) => {
            stream.push_partial(output, |partial| AssistantMessageEvent::ThinkingEnd {
                content_index: output.content.len() - 1,
                content: thinking.thinking.to_string(),
                partial,
            });
        }
        Some(AssistantContentBlock::ToolCall(_)) | None => {}
    }
}

/// `value || 0` for a token count.
fn count(object: &JsonValue, key: &str) -> u64 {
    object.get(key).and_then(JsonValue::as_u64).unwrap_or(0)
}

fn handle_chunk(
    kind: &GoogleApiKind,
    model: &Model,
    chunk: &JsonValue,
    output: &mut AssistantMessage,
    stream: &AssistantMessageEventStream,
) -> Result<(), Thrown> {
    // `output.responseId ||= chunk.responseId`.
    if output.response_id.as_deref().is_none_or(str::is_empty) {
        output.response_id = chunk
            .get("responseId")
            .and_then(JsonValue::as_str)
            .map(str::to_owned);
    }
    let candidate = chunk
        .get("candidates")
        .and_then(JsonValue::as_array)
        .and_then(|candidates| candidates.first());
    let parts = candidate
        .and_then(|candidate| candidate.get("content"))
        .and_then(|content| content.get("parts"))
        .filter(|parts| js_truthy(parts));
    if let Some(parts) = parts {
        let Some(parts) = parts.as_array() else {
            return Err(
                ErrorObject::named("TypeError", "candidate.content.parts is not iterable").thrown(),
            );
        };
        for part in parts {
            handle_part(kind, part, output, stream);
        }
    }

    if let Some(reason) = candidate
        .and_then(|candidate| candidate.get("finishReason"))
        .filter(|reason| js_truthy(reason))
    {
        let finish_reason = js_to_string(reason);
        output.stop_reason = map_stop_reason(&finish_reason)?;
        output.raw_stop_reason = Some(finish_reason);
        if output.stop_reason == StopReason::Stop
            && output
                .content
                .iter()
                .any(|block| matches!(block, AssistantContentBlock::ToolCall(_)))
        {
            output.stop_reason = StopReason::ToolUse;
        }
    }

    if let Some(usage) = chunk.get("usageMetadata").filter(|usage| js_truthy(usage)) {
        let cached = count(usage, "cachedContentTokenCount");
        let thoughts = count(usage, "thoughtsTokenCount");
        output.usage = Usage {
            input: count(usage, "promptTokenCount").saturating_sub(cached),
            output: count(usage, "candidatesTokenCount") + thoughts,
            cache_read: cached,
            cache_write: 0,
            cache_write_1h: None,
            reasoning: Some(thoughts),
            total_tokens: count(usage, "totalTokenCount"),
            cost: eukhe_types::pi_ai::UsageCost::default(),
        };
        calculate_cost(model, &mut output.usage);
    }
    Ok(())
}

fn handle_part(
    kind: &GoogleApiKind,
    part: &JsonValue,
    output: &mut AssistantMessage,
    stream: &AssistantMessageEventStream,
) {
    let signature = part.get("thoughtSignature").and_then(JsonValue::as_str);
    if let Some(text) = part.get("text") {
        let text = js_to_string(text);
        let is_thinking = is_thinking_part(part.get("thought"), signature);
        let continuing = matches!(
            (output.content.last(), is_thinking),
            (Some(AssistantContentBlock::Thinking(_)), true)
                | (Some(AssistantContentBlock::Text(_)), false)
        );
        if !continuing {
            close_block(output, stream);
            if is_thinking {
                output
                    .content
                    .push(AssistantContentBlock::Thinking(ThinkingContent::default()));
                stream.push_partial(output, |partial| AssistantMessageEvent::ThinkingStart {
                    content_index: output.content.len() - 1,
                    partial,
                });
            } else {
                output
                    .content
                    .push(AssistantContentBlock::Text(TextContent::new("")));
                stream.push_partial(output, |partial| AssistantMessageEvent::TextStart {
                    content_index: output.content.len() - 1,
                    partial,
                });
            }
        }
        let index = output.content.len() - 1;
        match &mut output.content[index] {
            AssistantContentBlock::Thinking(thinking) => {
                thinking.thinking = format!("{}{text}", thinking.thinking).into();
                thinking.thinking_signature =
                    retain_thought_signature(thinking.thinking_signature.take(), signature);
                stream.push_partial(output, |partial| AssistantMessageEvent::ThinkingDelta {
                    content_index: index,
                    delta: text,
                    partial,
                });
            }
            AssistantContentBlock::Text(block) => {
                block.text = format!("{}{text}", block.text).into();
                block.text_signature =
                    retain_thought_signature(block.text_signature.take(), signature);
                stream.push_partial(output, |partial| AssistantMessageEvent::TextDelta {
                    content_index: index,
                    delta: text,
                    partial,
                });
            }
            AssistantContentBlock::ToolCall(_) => {}
        }
    }

    let function_call = part.get("functionCall");
    if let Some(function_call) = function_call.filter(|call| js_truthy(call)) {
        close_block(output, stream);
        push_tool_call(kind, function_call, signature, output, stream);
    }
}

/// A `functionCall` part: a complete tool call with its three events.
fn push_tool_call(
    kind: &GoogleApiKind,
    function_call: &JsonValue,
    signature: Option<&str>,
    output: &mut AssistantMessage,
    stream: &AssistantMessageEventStream,
) {
    // Generate a unique ID if none is provided or it is a duplicate.
    let name_value = function_call.get("name");
    let tool_call_id = function_call
        .get("id")
        .filter(|id| js_truthy(id))
        .map(js_to_string)
        .filter(|provided| {
            !output.content.iter().any(
            |block| matches!(block, AssistantContentBlock::ToolCall(call) if call.id == *provided),
        )
        })
        .unwrap_or_else(|| {
            format!(
                "{}_{}_{}",
                name_value.map_or_else(|| "undefined".to_owned(), js_to_string),
                now_ms(),
                kind.next_tool_call_number()
            )
        });
    let tool_call = ToolCall {
        id: tool_call_id,
        name: name_value
            .filter(|name| js_truthy(name))
            .map_or_default(js_to_string),
        arguments: function_call
            .get("args")
            .and_then(JsonValue::as_object)
            .cloned()
            .unwrap_or_default(),
        thought_signature: retain_thought_signature(None, signature),
        namespace: None,
    };
    let delta = json_stringify(&JsonValue::Object(tool_call.arguments.clone()));
    output
        .content
        .push(AssistantContentBlock::ToolCall(tool_call.clone()));
    let index = output.content.len() - 1;
    stream.push_partial(output, |partial| AssistantMessageEvent::ToolCallStart {
        content_index: index,
        partial,
    });
    stream.push_partial(output, |partial| AssistantMessageEvent::ToolCallDelta {
        content_index: index,
        delta,
        partial,
    });
    stream.push_partial(output, |partial| AssistantMessageEvent::ToolCallEnd {
        content_index: index,
        tool_call,
        partial,
    });
}
