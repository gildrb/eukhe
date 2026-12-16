//! Sending the request with provider retries, and folding the Anthropic
//! stream events into the assistant message (the `for await` loop of TS
//! `stream` and `mapStopReason`).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_types::pi_ai::{
    AssistantContentBlock, AssistantMessage, AssistantMessageDiagnostic, AssistantMessageEvent,
    DiagnosticKind, JsonObject, JsonValue, Model, Partial, StopReason, StreamFailureKind,
    TextContent, ThinkingContent, Tool, ToolCall, Usage,
};
use reqwest::header::HeaderMap;

use super::client::{RequestFailure, RequestOptions, SdkClient};
use super::params::from_claude_code_name;
use super::sse::AnthropicEvents;
use super::tags::{BlockType, DeltaType, EventType};
use super::{model_compat, AnthropicOptions, StreamFailure};
use crate::models::calculate_cost;
use crate::utils::diagnostics::{append_assistant_message_diagnostic, ErrorObject, Thrown};
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::js::js_to_string;
use crate::utils::json_parse::{parse_streaming_json_object, parse_tool_call_arguments};
use crate::utils::provider_retry::{retry_provider_request, ProviderRetryOptions};
use crate::utils::stream_failure::{
    stream_failure_from_stop_reason, ConnectionErrorKind, ConnectionErrorProfile,
    ProviderConnectionError, ProviderError, StreamFailureError, StreamFailureInfo,
};
use crate::utils::wire_type::wire_type;

fn header_map_to_hash(headers: &HeaderMap) -> HashMap<String, String> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.as_str().to_owned(), value.to_owned()))
        })
        .collect()
}

/// The eukhe stream-failure classification of a request failure.
fn request_diagnostic(failure: &RequestFailure) -> ProviderError {
    if let Some((status, body, headers)) = &failure.http {
        return ProviderError::from_http_status_body(*status, body, header_map_to_hash(headers));
    }
    if let Some(connection) = &failure.connection {
        return ProviderError::Connection(ProviderConnectionError {
            kind: if connection.timeout {
                ConnectionErrorKind::Timeout
            } else {
                ConnectionErrorKind::Connect
            },
            profile: ConnectionErrorProfile::Sdk,
            cause: connection.cause.clone(),
        });
    }
    ProviderError::Message(failure.thrown.to_string())
}

/// TS `retryProviderRequest(() => client.beta.messages.create(...).asResponse(), ...)`.
pub(crate) async fn send_with_retries(
    client: &SdkClient,
    params: JsonObject,
    options: &AnthropicOptions,
) -> Result<reqwest::Response, StreamFailure> {
    let request = &options.stream.request;
    let request_options = RequestOptions {
        signal: request.signal.clone(),
        timeout_ms: request.timeout_ms,
    };
    let last_failure: Mutex<Option<(Thrown, ProviderError)>> = Mutex::new(None);
    let result = retry_provider_request(
        || async {
            match client
                .create_message_stream(params.clone(), &request_options)
                .await
            {
                Ok(response) => Ok(response),
                Err(failure) => {
                    let diagnostic = request_diagnostic(&failure);
                    *last_failure.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some((failure.thrown.clone(), diagnostic));
                    Err(failure.thrown)
                }
            }
        },
        &ProviderRetryOptions::of(request, None),
    )
    .await;
    result.map_err(|thrown| {
        let diagnostic = last_failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .filter(|(source, _)| std::sync::Arc::ptr_eq(source, &thrown))
            .map_or_else(
                || ProviderError::Message(thrown.to_string()),
                |(_, diagnostic)| diagnostic,
            );
        StreamFailure {
            thrown,
            diagnostic: Box::new(diagnostic),
        }
    })
}

/// A stop reason [`map_stop_reason`] does not know.
#[derive(Debug, thiserror::Error)]
#[error("Unhandled stop reason: {reason}")]
struct UnhandledStopReason {
    reason: String,
}

/// TS `mapStopReason`.
fn map_stop_reason(
    reason: &str,
    stop_details: Option<&JsonValue>,
) -> Result<(StopReason, Option<String>), UnhandledStopReason> {
    match reason {
        "end_turn" | "pause_turn" | "stop_sequence" => Ok((StopReason::Stop, None)),
        "max_tokens" => Ok((StopReason::Length, None)),
        "tool_use" => Ok((StopReason::ToolUse, None)),
        "refusal" => {
            let explanation = stop_details
                .and_then(|details| details.get("explanation"))
                .and_then(JsonValue::as_str)
                .filter(|text| !text.is_empty())
                .unwrap_or("The model refused to complete the request");
            Ok((StopReason::Error, Some(explanation.to_owned())))
        }
        "sensitive" => Ok((
            StopReason::Error,
            Some("Provider stopped with: sensitive".to_owned()),
        )),
        other => Err(UnhandledStopReason {
            reason: other.to_owned(),
        }),
    }
}

/// JS `===` between two (possibly undefined) JSON values.
fn js_strict_equal(left: Option<&JsonValue>, right: Option<&JsonValue>) -> bool {
    match (left, right) {
        (None, None) | (Some(JsonValue::Null), Some(JsonValue::Null)) => true,
        (Some(JsonValue::Bool(a)), Some(JsonValue::Bool(b))) => a == b,
        (Some(JsonValue::Number(a)), Some(JsonValue::Number(b))) => a.as_f64() == b.as_f64(),
        (Some(JsonValue::String(a)), Some(JsonValue::String(b))) => a == b,
        _ => false,
    }
}

/// JS `x || 0` / `x != null` on a token count.
fn token_count(value: Option<&JsonValue>) -> Option<u64> {
    let number = value?.as_f64()?;
    // Token counts are non-negative integers on the wire.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some(number.max(0.0) as u64)
}

fn type_error(property: &str) -> StreamFailure {
    StreamFailure::plain(
        ErrorObject::named(
            "TypeError",
            format!("Cannot read properties of undefined (reading '{property}')"),
        )
        .thrown(),
    )
}

/// Streaming scratch kept beside `output.content`: the wire `index` (TS
/// deletes it at `content_block_stop`) and the tool-call `partialJson`.
#[derive(Default)]
struct BlockScratch {
    index: Vec<Option<JsonValue>>,
    partial_json: Vec<String>,
}

impl BlockScratch {
    fn find(&self, index: Option<&JsonValue>) -> Option<usize> {
        self.index
            .iter()
            .position(|candidate| js_strict_equal(candidate.as_ref(), index))
    }
}

fn update_total_and_cost(output: &mut AssistantMessage, usage_model: &Model) {
    let usage = &mut output.usage;
    usage.total_tokens = usage.component_tokens();
    calculate_cost(usage_model, usage);
}

/// The token counts one wire `usage` object reports (`None`: absent).
struct WireUsage {
    input: Option<u64>,
    output: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
    cache_write_1h: Option<u64>,
    reasoning: Option<u64>,
}

impl WireUsage {
    fn read(usage: &JsonValue) -> Self {
        Self {
            input: token_count(usage.get("input_tokens")),
            output: token_count(usage.get("output_tokens")),
            cache_read: token_count(usage.get("cache_read_input_tokens")),
            cache_write: token_count(usage.get("cache_creation_input_tokens")),
            cache_write_1h: token_count(
                usage
                    .get("cache_creation")
                    .and_then(|creation| creation.get("ephemeral_1h_input_tokens")),
            ),
            reasoning: token_count(
                usage
                    .get("output_tokens_details")
                    .and_then(|details| details.get("thinking_tokens")),
            ),
        }
    }

    /// `message_start`: every count is replaced, an absent one by 0; the
    /// reasoning split keeps its value.
    fn replace(self, usage: &mut Usage) {
        usage.input = self.input.unwrap_or(0);
        usage.output = self.output.unwrap_or(0);
        usage.cache_read = self.cache_read.unwrap_or(0);
        usage.cache_write = self.cache_write.unwrap_or(0);
        usage.cache_write_1h = Some(self.cache_write_1h.unwrap_or(0));
    }

    /// `message_delta`: only the reported counts overwrite.
    fn overwrite(self, usage: &mut Usage) {
        usage.input = self.input.unwrap_or(usage.input);
        usage.output = self.output.unwrap_or(usage.output);
        usage.cache_read = self.cache_read.unwrap_or(usage.cache_read);
        usage.cache_write = self.cache_write.unwrap_or(usage.cache_write);
        usage.cache_write_1h = self.cache_write_1h.or(usage.cache_write_1h);
        usage.reasoning = self.reasoning.or(usage.reasoning);
    }
}

/// The model that bills the response: an allowed fallback model the
/// server answered with bills at its own cost; anything else bills as the
/// requested model.
fn billed_model<'a>(model: &'a Model, response_model: Option<&str>) -> Cow<'a, Model> {
    response_model
        .filter(|response_model| *response_model != model.id.as_ref())
        .and_then(|response_model| {
            let fallback = model_compat(model)?
                .allowed_fallback_models
                .as_ref()?
                .iter()
                .find(|fallback| {
                    fallback.provider == model.provider && fallback.model == response_model
                })?;
            Some(Cow::Owned(Model {
                id: Arc::from(response_model),
                cost: fallback.cost.clone(),
                ..model.clone()
            }))
        })
        .unwrap_or(Cow::Borrowed(model))
}

/// Any `message_stop` satisfies the stream, even before a repeated start.
enum MessagePhase {
    BeforeStart,
    Started,
    Stopped,
}

/// The assistant message being folded from the stream, and the state kept
/// beside it between events.
struct EventFold<'a> {
    model: &'a Model,
    is_oauth: bool,
    current_tools: &'a [Tool],
    output: &'a mut AssistantMessage,
    /// The model whose prices bill the usage ([`billed_model`]).
    usage_model: Cow<'a, Model>,
    input_transformations: Option<Vec<JsonValue>>,
    scratch: BlockScratch,
    stream: &'a AssistantMessageEventStream,
    phase: MessagePhase,
}

impl EventFold<'_> {
    fn emit(&self, event: impl FnOnce(Partial) -> AssistantMessageEvent) {
        self.stream.push_partial(self.output, event);
    }

    /// Fold the wire event and publish its block transition, if any.
    fn apply(&mut self, event: &JsonValue) -> Result<(), StreamFailure> {
        match wire_type(event) {
            Some(EventType::MessageStart) => {
                if let MessagePhase::BeforeStart = self.phase {
                    self.phase = MessagePhase::Started;
                }
                return self.message_start(event);
            }
            Some(EventType::ContentBlockStart) => return self.content_block_start(event),
            Some(EventType::ContentBlockDelta) => self.content_block_delta(event),
            Some(EventType::ContentBlockStop) => self.content_block_stop(event),
            Some(EventType::MessageDelta) => return self.message_delta(event),
            Some(EventType::MessageStop) => self.phase = MessagePhase::Stopped,
            Some(EventType::Error) | None => {}
        }
        Ok(())
    }

    /// Keep the `input_transformations` array `holder` carries, if any.
    fn note_input_transformations(&mut self, holder: &JsonValue) {
        if let Some(JsonValue::Array(transformations)) = holder.get("input_transformations") {
            self.input_transformations = Some(transformations.clone());
        }
    }

    fn message_start(&mut self, event: &JsonValue) -> Result<(), StreamFailure> {
        let Some(message) = event.get("message") else {
            return Err(type_error("id"));
        };
        if let Some(id) = message.get("id").and_then(JsonValue::as_str) {
            self.output.response_id = Some(id.to_owned());
        }
        self.note_input_transformations(message);
        let response_model = message.get("model").and_then(JsonValue::as_str);
        if response_model != Some(self.model.id.as_ref()) {
            self.output.response_model = response_model.map(str::to_owned);
        }
        self.usage_model = billed_model(self.model, response_model);
        let Some(usage) = message.get("usage") else {
            return Err(type_error("input_tokens"));
        };
        WireUsage::read(usage).replace(&mut self.output.usage);
        update_total_and_cost(self.output, &self.usage_model);
        Ok(())
    }

    fn start_block(
        &mut self,
        event: &JsonValue,
        block: AssistantContentBlock,
        start: impl FnOnce(Partial) -> AssistantMessageEvent,
    ) {
        self.output.content.push(block);
        self.scratch.index.push(event.get("index").cloned());
        self.scratch.partial_json.push(String::new());
        self.emit(start);
    }

    fn content_block_start(&mut self, event: &JsonValue) -> Result<(), StreamFailure> {
        let Some(block) = event.get("content_block") else {
            return Err(type_error("type"));
        };
        let content_index = self.output.content.len();
        let text = |key: &str| block.get(key).and_then(JsonValue::as_str);
        let thinking_start = |partial| AssistantMessageEvent::ThinkingStart {
            content_index,
            partial,
        };
        match wire_type(block) {
            Some(BlockType::Text) => self.start_block(
                event,
                AssistantContentBlock::Text(TextContent::new(text("text").unwrap_or(""))),
                |partial| AssistantMessageEvent::TextStart {
                    content_index,
                    partial,
                },
            ),
            Some(BlockType::Thinking) => self.start_block(
                event,
                AssistantContentBlock::Thinking(ThinkingContent {
                    thinking: text("thinking").unwrap_or("").into(),
                    thinking_signature: Some(text("signature").unwrap_or("").to_owned()),
                    redacted: None,
                }),
                thinking_start,
            ),
            Some(BlockType::RedactedThinking) => self.start_block(
                event,
                AssistantContentBlock::Thinking(ThinkingContent {
                    thinking: Arc::from("[Reasoning redacted]"),
                    thinking_signature: text("data").map(str::to_owned),
                    redacted: Some(true),
                }),
                thinking_start,
            ),
            Some(BlockType::ToolUse) => {
                let name = text("name").unwrap_or("");
                let call = ToolCall {
                    id: text("id").unwrap_or("").to_owned(),
                    name: if self.is_oauth {
                        from_claude_code_name(name, self.current_tools)
                    } else {
                        name.to_owned()
                    },
                    arguments: block
                        .get("input")
                        .and_then(JsonValue::as_object)
                        .cloned()
                        .unwrap_or_default(),
                    ..ToolCall::default()
                };
                self.start_block(event, AssistantContentBlock::ToolCall(call), |partial| {
                    AssistantMessageEvent::ToolCallStart {
                        content_index,
                        partial,
                    }
                });
            }
            Some(BlockType::Fallback) if !self.output.content.is_empty() => {
                return Err(StreamFailure::message(
                    "Anthropic performed an unsupported mid-output model fallback",
                ));
            }
            Some(
                BlockType::Fallback
                | BlockType::Image
                | BlockType::ToolResult
                | BlockType::ToolAddition
                | BlockType::ToolRemoval
                | BlockType::WebSearchToolResult
                | BlockType::WebSearchResult,
            )
            | None => {}
        }
        Ok(())
    }

    fn content_block_delta(&mut self, event: &JsonValue) {
        let delta = event.get("delta");
        let Some(content_index) = self.scratch.find(event.get("index")) else {
            return;
        };
        // JS concatenation converts a missing field to "undefined".
        let field = |key: &str| {
            delta
                .and_then(|delta| delta.get(key))
                .map_or_else(|| "undefined".to_owned(), js_to_string)
        };

        let block = &mut self.output.content[content_index];
        match delta.and_then(wire_type) {
            Some(DeltaType::Text) => {
                let AssistantContentBlock::Text(block) = block else {
                    return;
                };
                let text = field("text");
                block.text = format!("{}{text}", block.text).into();
                self.emit(|partial| AssistantMessageEvent::TextDelta {
                    content_index,
                    delta: text,
                    partial,
                });
            }
            Some(DeltaType::Thinking) => {
                let AssistantContentBlock::Thinking(block) = block else {
                    return;
                };
                let text = field("thinking");
                block.thinking = format!("{}{text}", block.thinking).into();
                self.emit(|partial| AssistantMessageEvent::ThinkingDelta {
                    content_index,
                    delta: text,
                    partial,
                });
            }
            Some(DeltaType::InputJson) => {
                let AssistantContentBlock::ToolCall(block) = block else {
                    return;
                };
                let text = field("partial_json");
                let partial_json = &mut self.scratch.partial_json[content_index];
                partial_json.push_str(&text);
                block.arguments = parse_streaming_json_object(Some(partial_json));
                self.emit(|partial| AssistantMessageEvent::ToolCallDelta {
                    content_index,
                    delta: text,
                    partial,
                });
            }
            Some(DeltaType::Signature) => {
                let AssistantContentBlock::Thinking(block) = block else {
                    return;
                };
                let signature = block.thinking_signature.get_or_insert_with(String::new);
                signature.push_str(&field("signature"));
            }
            None => {}
        }
    }

    fn content_block_stop(&mut self, event: &JsonValue) {
        let Some(content_index) = self.scratch.find(event.get("index")) else {
            return;
        };
        self.scratch.index[content_index] = None;
        match &mut self.output.content[content_index] {
            AssistantContentBlock::Text(block) => {
                let content = block.text.to_string();
                self.emit(|partial| AssistantMessageEvent::TextEnd {
                    content_index,
                    content,
                    partial,
                });
            }
            AssistantContentBlock::Thinking(block) => {
                let content = block.thinking.to_string();
                self.emit(|partial| AssistantMessageEvent::ThinkingEnd {
                    content_index,
                    content,
                    partial,
                });
            }
            AssistantContentBlock::ToolCall(block) => {
                let input = std::mem::take(&mut self.scratch.partial_json[content_index]);
                block.arguments = parse_tool_call_arguments(Some(&input));
                let tool_call = block.clone();
                self.emit(|partial| AssistantMessageEvent::ToolCallEnd {
                    content_index,
                    tool_call,
                    partial,
                });
            }
        }
    }

    fn message_delta(&mut self, event: &JsonValue) -> Result<(), StreamFailure> {
        self.note_input_transformations(event);
        let delta = event.get("delta");
        if let Some(reason) = delta
            .and_then(|delta| delta.get("stop_reason"))
            .and_then(JsonValue::as_str)
            .filter(|reason| !reason.is_empty())
        {
            self.output.raw_stop_reason = Some(reason.to_owned());
            let (stop_reason, error_message) =
                map_stop_reason(reason, delta.and_then(|delta| delta.get("stop_details")))
                    .map_err(|error| StreamFailure::message(error.to_string()))?;
            self.output.stop_reason = stop_reason;
            if let Some(error_message) = error_message {
                self.output.error_message = Some(error_message);
            }
        }
        if let Some(usage) = event.get("usage").filter(|usage| usage.is_object()) {
            WireUsage::read(usage).overwrite(&mut self.output.usage);
        }
        update_total_and_cost(self.output, &self.usage_model);
        Ok(())
    }
}

/// The diagnostic recording the server's input transformations: the
/// `type`, `path` and `reason` of each.
fn input_transformations_diagnostic(transformations: &[JsonValue]) -> AssistantMessageDiagnostic {
    let details: Vec<JsonValue> = transformations
        .iter()
        .map(|transformation| {
            let entry: JsonObject = ["type", "path", "reason"]
                .into_iter()
                .filter_map(|key| {
                    transformation
                        .get(key)
                        .filter(|value| !value.is_null())
                        .map(|value| (key.to_owned(), value.clone()))
                })
                .collect();
            JsonValue::Object(entry)
        })
        .collect();
    let mut detail_object = JsonObject::new();
    detail_object.insert("transformations".into(), JsonValue::Array(details));
    AssistantMessageDiagnostic {
        kind: DiagnosticKind::AnthropicInputTransformations,
        error: None,
        details: Some(detail_object),
    }
}

/// The event loop of TS `stream`, from the first event to the final checks.
pub(crate) async fn consume(
    model: &Model,
    response: reqwest::Response,
    options: &AnthropicOptions,
    is_oauth: bool,
    current_tools: &[Tool],
    output: &mut AssistantMessage,
    stream: &AssistantMessageEventStream,
) -> Result<crate::api::DoneReason, StreamFailure> {
    let request = &options.stream.request;
    let mut fold = EventFold {
        model,
        is_oauth,
        current_tools,
        output,
        usage_model: Cow::Borrowed(model),
        input_transformations: None,
        scratch: BlockScratch::default(),
        stream,
        phase: MessagePhase::BeforeStart,
    };
    let mut events = AnthropicEvents::new(response, request.signal.clone());
    while let Some(event) = events.next().await? {
        if let Some(observer) = &options.stream.on_provider_stream_event {
            observer(&event, model)
                .await
                .map_err(StreamFailure::plain)?;
        }
        fold.apply(&event)?;
    }
    if let MessagePhase::Started = fold.phase {
        let message = "Anthropic stream ended before message_stop";
        return Err(StreamFailure {
            thrown: ErrorObject::new(message).thrown(),
            diagnostic: Box::new(ProviderError::StreamFailure(StreamFailureError {
                message: message.to_owned(),
                info: StreamFailureInfo {
                    kind: StreamFailureKind::MalformedResponse,
                    request_id: events.request_id().map(str::to_owned),
                    ..StreamFailureInfo::unknown()
                },
            })),
        });
    }
    let input_transformations = fold.input_transformations;

    if request
        .signal
        .as_ref()
        .is_some_and(eukhe_chord::context::AbortSignal::aborted)
    {
        return Err(StreamFailure::message("Request was aborted"));
    }
    let reason =
        crate::api::checked_reason(output.stop_reason).map_err(|unfinished| match unfinished {
            crate::api::Unfinished::Pending => {
                StreamFailure::message("Anthropic stream ended without a stop reason")
            }
            crate::api::Unfinished::Failed => StreamFailure {
                thrown: crate::api::stop_error(output),
                diagnostic: Box::new(ProviderError::StreamFailure(
                    stream_failure_from_stop_reason(
                        output.raw_stop_reason.as_deref(),
                        events.request_id(),
                    ),
                )),
            },
        })?;
    if let Some(transformations) = input_transformations.filter(|items| !items.is_empty()) {
        append_assistant_message_diagnostic(
            output,
            input_transformations_diagnostic(&transformations),
        );
    }
    Ok(reason)
}
