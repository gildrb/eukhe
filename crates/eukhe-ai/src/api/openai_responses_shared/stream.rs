//! TS `processResponsesStream`: folds `OpenAI` Responses stream events into
//! the assistant message and emits the normalized events.
//!
//! The TS streaming scratch fields of a tool-call block (`partialJson`,
//! `customInput`) are kept beside the message, keyed by content index, so
//! the blocks never carry them; a block is unfinished while it has scratch.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use futures::{Stream, StreamExt};
use serde_json::json;

use eukhe_types::pi_ai::TextSignaturePhase;

use super::tags::{EventType, ItemType, PartType};
use super::{GrammarToolInputProperties, JsonObject};
use crate::api::constrained_sampling::{
    append_grammar_tool_input_json_delta, GrammarInputClose, GrammarToolInputJsonBuffer,
};
use crate::models::{apply_service_tier_pricing, calculate_cost};
use crate::types::{
    AssistantContentBlock, AssistantMessage, AssistantMessageEvent, JsonValue, Model,
    OnProviderStreamEvent, Partial, StopReason, TextContent, ThinkingContent, ToolCall, Usage,
    UsageCost,
};
use crate::utils::diagnostics::{ErrorObject, Thrown};
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::js::{js_to_string, js_truthy, json_stringify};
use crate::utils::json_parse::{
    json_parse, parse_streaming_json_object, parse_tool_call_arguments,
};
use crate::utils::text::join_with;
use crate::utils::wire_type::{wire_tag, wire_type};

/// TS `resolveServiceTier(responseServiceTier, requestServiceTier)`.
pub type ResolveServiceTierFn =
    Arc<dyn Fn(Option<&str>, Option<&str>) -> Option<String> + Send + Sync>;

/// TS `OpenAIResponsesStreamOptions`.
#[derive(Clone, Default)]
pub struct OpenAIResponsesStreamOptions {
    pub on_provider_stream_event: Option<OnProviderStreamEvent>,
    /// The requested `service_tier` wire value.
    pub service_tier: Option<String>,
    pub grammar_tool_input_properties: Option<GrammarToolInputProperties>,
    pub resolve_service_tier: Option<ResolveServiceTierFn>,
}

impl fmt::Debug for OpenAIResponsesStreamOptions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OpenAIResponsesStreamOptions")
            .field(
                "on_provider_stream_event",
                &self
                    .on_provider_stream_event
                    .as_ref()
                    .map(|_| "OnProviderStreamEvent"),
            )
            .field("service_tier", &self.service_tier)
            .field(
                "grammar_tool_input_properties",
                &self.grammar_tool_input_properties,
            )
            .field(
                "resolve_service_tier",
                &self
                    .resolve_service_tier
                    .as_ref()
                    .map(|_| "ResolveServiceTierFn"),
            )
            .finish()
    }
}

/// `new Error(message)`.
fn error(message: impl Into<String>) -> Thrown {
    ErrorObject::new(message).thrown()
}

/// A JS template-literal interpolation of an optional JSON value.
fn template(value: Option<&JsonValue>) -> String {
    value.map_or_else(|| "undefined".to_owned(), js_to_string)
}

/// The truthy `key` field of `response_error`, stringified, or `fallback`.
fn error_detail(response_error: Option<&JsonValue>, key: &str, fallback: &str) -> String {
    response_error
        .and_then(|error| error.get(key))
        .filter(|value| js_truthy(value))
        .map_or_else(|| fallback.to_owned(), js_to_string)
}

/// `array?.map(...).join(sep)`: `undefined`/`null` join as "".
fn join_parts(
    value: Option<&JsonValue>,
    separator: &str,
    field: impl Fn(&JsonValue) -> &'static str,
) -> String {
    let Some(JsonValue::Array(items)) = value else {
        return String::new();
    };
    join_with(
        separator,
        items.iter().map(|item| match item.get(field(item)) {
            None | Some(JsonValue::Null) => String::new(),
            Some(value) => js_to_string(value),
        }),
    )
}

/// TS `customInput` scratch of a grammar tool call.
#[derive(Debug, Clone)]
struct CustomInput {
    property: String,
    json_buffer: GrammarToolInputJsonBuffer,
}

impl CustomInput {
    fn current<'a>(&self, block: &'a ToolCall) -> &'a str {
        block
            .arguments
            .get(&self.property)
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
    }

    fn append(
        &mut self,
        block: &mut ToolCall,
        input: String,
        close: GrammarInputClose,
    ) -> Result<Option<String>, Thrown> {
        let delta = append_grammar_tool_input_json_delta(
            &mut self.json_buffer,
            &self.property,
            &input,
            close,
        )?;
        block
            .arguments
            .insert(self.property.clone(), JsonValue::String(input));
        Ok(delta)
    }
}

/// Whether the call holds a final parse of its buffered text. A
/// streaming preview may have auto-closed truncated JSON.
#[derive(PartialEq, Eq)]
enum ArgumentParse {
    Pending,
    Final,
}

/// One buffer per unfinished tool call, even when a later item reuses
/// its output index. Only the matching kind of event can update it.
enum ToolScratch {
    Function {
        partial: String,
        parse: ArgumentParse,
    },
    Custom(CustomInput),
}

/// A JS `Map` key for `event.output_index` (which may be absent).
fn slot_key(event: &JsonValue) -> String {
    event
        .get("output_index")
        .map_or_else(|| "undefined".to_owned(), json_stringify)
}

/// TS `encodeTextSignatureV1(id, phase)`: `{ v: 1, id, phase? }`.
fn encode_text_signature(id: Option<&JsonValue>, phase: Option<&JsonValue>) -> String {
    let mut payload = JsonObject::new();
    payload.insert("v".to_owned(), json!(1));
    if let Some(id) = id {
        payload.insert("id".to_owned(), id.clone());
    }
    if let Some(phase) = phase.filter(|phase| js_truthy(phase)) {
        payload.insert("phase".to_owned(), phase.clone());
    }
    json_stringify(&JsonValue::Object(payload))
}

pub(in crate::api) struct Processor<'a> {
    pub(in crate::api) output: &'a mut AssistantMessage,
    stream: &'a AssistantMessageEventStream,
    model: &'a Model,
    options: &'a OpenAIResponsesStreamOptions,
    saw_terminal_response_event: bool,
    output_slots: HashMap<String, usize>,
    reasoning_blocks_by_id: HashMap<String, usize>,
    scratch: HashMap<usize, ToolScratch>,
}

impl<'a> Processor<'a> {
    pub(in crate::api) fn new(
        output: &'a mut AssistantMessage,
        stream: &'a AssistantMessageEventStream,
        model: &'a Model,
        options: &'a OpenAIResponsesStreamOptions,
    ) -> Self {
        Self {
            output,
            stream,
            model,
            options,
            saw_terminal_response_event: false,
            output_slots: HashMap::new(),
            reasoning_blocks_by_id: HashMap::new(),
            scratch: HashMap::new(),
        }
    }

    /// Push the non-terminal event built around the live partial.
    fn emit(&self, event: impl FnOnce(Partial) -> AssistantMessageEvent) {
        self.stream.push_partial(self.output, event);
    }

    fn start_block(
        &mut self,
        block: AssistantContentBlock,
        start: impl FnOnce(Partial) -> AssistantMessageEvent,
    ) {
        self.output.content.push(block);
        self.emit(start);
    }

    fn push_tool_call_delta(&self, content_index: usize, delta: Option<String>) {
        if let Some(delta) = delta {
            self.emit(|partial| AssistantMessageEvent::ToolCallDelta {
                content_index,
                delta,
                partial,
            });
        }
    }

    fn tool_input(&mut self, key: &str) -> Option<(usize, &mut ToolCall, &mut ToolScratch)> {
        let index = *self.output_slots.get(key)?;
        let AssistantContentBlock::ToolCall(block) = &mut self.output.content[index] else {
            return None;
        };
        Some((index, block, self.scratch.get_mut(&index)?))
    }

    fn create_slot(&mut self, key: String, kind: ItemType, item: &JsonValue) -> Option<usize> {
        let content_index = self.output.content.len();
        match kind {
            ItemType::Reasoning => self.start_block(
                AssistantContentBlock::Thinking(ThinkingContent::default()),
                |partial| AssistantMessageEvent::ThinkingStart {
                    content_index,
                    partial,
                },
            ),
            ItemType::Message => self.start_block(
                AssistantContentBlock::Text(TextContent::new("")),
                |partial| AssistantMessageEvent::TextStart {
                    content_index,
                    partial,
                },
            ),
            ItemType::FunctionCall | ItemType::CustomToolCall => {
                let name = template(item.get("name"));
                let mut arguments = JsonObject::new();
                let scratch = if kind == ItemType::CustomToolCall {
                    let property = self
                        .options
                        .grammar_tool_input_properties
                        .as_ref()
                        .and_then(|grammar| grammar.get(&name))
                        .cloned()
                        .unwrap_or_else(|| "input".to_owned());
                    let input = item
                        .get("input")
                        .filter(|input| js_truthy(input))
                        .cloned()
                        .unwrap_or_else(|| json!(""));
                    arguments.insert(property.clone(), input);
                    ToolScratch::Custom(CustomInput {
                        property,
                        json_buffer: GrammarToolInputJsonBuffer::default(),
                    })
                } else {
                    let partial = item
                        .get("arguments")
                        .filter(|value| js_truthy(value))
                        .map_or_default(js_to_string);
                    ToolScratch::Function {
                        partial,
                        parse: ArgumentParse::Pending,
                    }
                };
                self.scratch.insert(content_index, scratch);
                let block = ToolCall {
                    id: format!(
                        "{}|{}",
                        template(item.get("call_id")),
                        template(item.get("id"))
                    ),
                    name,
                    arguments,
                    thought_signature: None,
                    namespace: item
                        .get("namespace")
                        .and_then(JsonValue::as_str)
                        .map(str::to_owned),
                };
                self.start_block(AssistantContentBlock::ToolCall(block), |partial| {
                    AssistantMessageEvent::ToolCallStart {
                        content_index,
                        partial,
                    }
                });
            }
            ItemType::FunctionCallOutput | ItemType::CustomToolCallOutput => return None,
        }
        self.output_slots.insert(key, content_index);
        Some(content_index)
    }

    /// TS `backfillReasoningSignatures`.
    fn backfill_reasoning_signatures(
        &mut self,
        response_output: &[JsonValue],
    ) -> Result<(), Thrown> {
        for item in response_output {
            if wire_type(item) != Some(ItemType::Reasoning)
                || !item.get("encrypted_content").is_some_and(js_truthy)
            {
                continue;
            }
            let Some(AssistantContentBlock::Thinking(block)) = self
                .reasoning_blocks_by_id
                .get(&template(item.get("id")))
                .and_then(|&index| self.output.content.get_mut(index))
            else {
                continue;
            };
            let Some(signature) = block
                .thinking_signature
                .as_deref()
                .filter(|signature| !signature.is_empty())
            else {
                continue;
            };
            let stored = json_parse(signature)
                .map_err(|error| ErrorObject::named("SyntaxError", error.message).thrown())?;
            if stored.get("encrypted_content").is_some_and(js_truthy) {
                continue;
            }
            let mut merged = match stored {
                JsonValue::Object(object) => object,
                _ => JsonObject::new(),
            };
            merged.insert(
                "encrypted_content".to_owned(),
                item.get("encrypted_content").cloned().unwrap_or_default(),
            );
            block.thinking_signature = Some(json_stringify(&JsonValue::Object(merged)));
        }
        Ok(())
    }

    /// TS `finalizeResponse`.
    fn finalize_response(&mut self, response: Option<&JsonValue>) -> Result<(), Thrown> {
        self.saw_terminal_response_event = true;
        let Some(response) = response.filter(|response| !response.is_null()) else {
            return Err(ErrorObject::named(
                "TypeError",
                format!(
                    "Cannot read properties of {} (reading 'output')",
                    if response.is_some() {
                        "null"
                    } else {
                        "undefined"
                    }
                ),
            )
            .thrown());
        };
        if let Some(JsonValue::Array(items)) = response.get("output") {
            self.backfill_reasoning_signatures(items)?;
        }
        if let Some(id) = response.get("id").filter(|id| js_truthy(id)) {
            self.output.response_id = Some(js_to_string(id));
        }
        if let Some(usage) = response.get("usage").filter(|usage| js_truthy(usage)) {
            let number = |value: Option<&JsonValue>| -> f64 {
                value.and_then(JsonValue::as_f64).unwrap_or(0.0)
            };
            let input_details = usage.get("input_tokens_details");
            let cached_tokens =
                number(input_details.and_then(|details| details.get("cached_tokens")));
            let cache_write_tokens =
                number(input_details.and_then(|details| details.get("cache_write_tokens")));
            // OpenAI includes cached and cache-write tokens in input_tokens, so subtract both.
            let input =
                (number(usage.get("input_tokens")) - cached_tokens - cache_write_tokens).max(0.0);
            self.output.usage = Usage {
                input: to_count(input),
                output: to_count(number(usage.get("output_tokens"))),
                cache_read: to_count(cached_tokens),
                cache_write: to_count(cache_write_tokens),
                cache_write_1h: None,
                reasoning: Some(to_count(number(
                    usage
                        .get("output_tokens_details")
                        .and_then(|details| details.get("reasoning_tokens")),
                ))),
                total_tokens: to_count(number(usage.get("total_tokens"))),
                cost: UsageCost::default(),
            };
        }
        calculate_cost(self.model, &mut self.output.usage);
        let response_tier = response.get("service_tier").and_then(JsonValue::as_str);
        let request_tier = self.options.service_tier.as_deref();
        let service_tier = match &self.options.resolve_service_tier {
            Some(resolve) => resolve(response_tier, request_tier),
            None => response_tier.or(request_tier).map(str::to_owned),
        };
        if let Some(service_tier) = service_tier {
            apply_service_tier_pricing(self.model, &mut self.output.usage, &service_tier);
        }
        // Map status to stop reason. For incomplete responses, retain the
        // provider's specific reason so max-output truncation and content
        // filtering stay distinct.
        let status = response.get("status").and_then(JsonValue::as_str);
        let incomplete_reason = response
            .get("incomplete_details")
            .and_then(|details| details.get("reason"))
            .and_then(JsonValue::as_str)
            .filter(|reason| !reason.is_empty());
        self.output.raw_stop_reason = match incomplete_reason {
            Some(reason) => Some(format!("{}.{reason}", status.unwrap_or("undefined"))),
            None => status.map(str::to_owned),
        };
        let mapped = map_stop_reason(status, incomplete_reason)?;
        self.output.stop_reason = mapped.stop_reason;
        self.output.error_message = mapped.error_message;
        if self.output.stop_reason == StopReason::Stop
            && self
                .output
                .content
                .iter()
                .any(|block| matches!(block, AssistantContentBlock::ToolCall(_)))
        {
            self.output.stop_reason = StopReason::ToolUse;
        }
        Ok(())
    }

    fn block(&mut self, key: &str) -> Option<(usize, &mut AssistantContentBlock)> {
        let index = *self.output_slots.get(key)?;
        Some((index, &mut self.output.content[index]))
    }

    #[allow(clippy::too_many_lines)] // Central dispatch of the Responses event types.
    pub(in crate::api) fn handle_event(
        &mut self,
        event_type: Option<EventType>,
        event: &JsonValue,
    ) -> Result<(), Thrown> {
        match event_type {
            Some(EventType::Created) => {
                let id = event
                    .get("response")
                    .and_then(|response| response.get("id"));
                self.output.response_id = id.map(js_to_string);
            }
            Some(EventType::OutputItemAdded | EventType::OutputItemDone) => {
                let item = event.get("item").unwrap_or(&JsonValue::Null);
                let Some(kind) = wire_type(item) else {
                    return Ok(());
                };
                if kind == ItemType::Message
                    && wire_tag(item, "phase") == Some(TextSignaturePhase::FinalAnswer)
                {
                    self.output.stop_reason = StopReason::Stop;
                }
                let key = slot_key(event);
                if event_type == Some(EventType::OutputItemAdded) {
                    self.create_slot(key, kind, item);
                } else {
                    self.handle_output_item_done(&key, kind, item)?;
                }
            }
            Some(
                EventType::ReasoningSummaryTextDelta
                | EventType::ReasoningTextDelta
                | EventType::ReasoningSummaryPartDone,
            ) => {
                let Some((content_index, AssistantContentBlock::Thinking(block))) =
                    self.block(&slot_key(event))
                else {
                    return Ok(());
                };
                let delta = if event_type == Some(EventType::ReasoningSummaryPartDone) {
                    "\n\n".to_owned()
                } else {
                    template(event.get("delta"))
                };
                block.thinking = format!("{}{delta}", block.thinking).into();
                self.emit(|partial| AssistantMessageEvent::ThinkingDelta {
                    content_index,
                    delta,
                    partial,
                });
            }
            Some(EventType::OutputTextDelta | EventType::RefusalDelta) => {
                let Some((content_index, AssistantContentBlock::Text(block))) =
                    self.block(&slot_key(event))
                else {
                    return Ok(());
                };
                let delta = template(event.get("delta"));
                block.text = format!("{}{delta}", block.text).into();
                self.emit(|partial| AssistantMessageEvent::TextDelta {
                    content_index,
                    delta,
                    partial,
                });
            }
            Some(EventType::FunctionCallArgumentsDelta | EventType::FunctionCallArgumentsDone) => {
                let Some((index, block, ToolScratch::Function { partial, parse })) =
                    self.tool_input(&slot_key(event))
                else {
                    return Ok(());
                };
                if event_type == Some(EventType::FunctionCallArgumentsDelta) {
                    let delta = template(event.get("delta"));
                    partial.push_str(&delta);
                    block.arguments = parse_streaming_json_object(Some(partial));
                    *parse = ArgumentParse::Pending;
                    self.push_tool_call_delta(index, Some(delta));
                } else {
                    let arguments = template(event.get("arguments"));
                    block.arguments = parse_tool_call_arguments(Some(&arguments));
                    *parse = ArgumentParse::Final;
                    let previous = std::mem::replace(partial, arguments);
                    match partial.strip_prefix(&previous) {
                        Some("") => {}
                        Some(delta) => {
                            let delta = delta.to_owned();
                            self.push_tool_call_delta(index, Some(delta));
                        }
                        // Rewritten arguments have no delta event: the live partial still takes them.
                        None => self.stream.publish_partial(self.output),
                    }
                }
            }
            Some(EventType::CustomToolCallInputDelta | EventType::CustomToolCallInputDone) => {
                let Some((index, block, ToolScratch::Custom(custom))) =
                    self.tool_input(&slot_key(event))
                else {
                    return Ok(());
                };
                let (input, close) = if event_type == Some(EventType::CustomToolCallInputDelta) {
                    (
                        format!("{}{}", custom.current(block), template(event.get("delta"))),
                        GrammarInputClose::KeepOpen,
                    )
                } else {
                    (template(event.get("input")), GrammarInputClose::Close)
                };
                let delta = custom.append(block, input, close)?;
                self.push_tool_call_delta(index, delta);
            }
            Some(EventType::Completed | EventType::Incomplete) => {
                self.finalize_response(event.get("response"))?;
            }
            Some(EventType::Error) => {
                return Err(error(format!(
                    "Error Code {}: {}",
                    template(event.get("code")),
                    template(event.get("message"))
                )));
            }
            Some(EventType::Failed) => {
                self.saw_terminal_response_event = true;
                let response = event.get("response");
                self.output.raw_stop_reason = response
                    .and_then(|response| response.get("status"))
                    .filter(|status| !status.is_null())
                    .map(js_to_string);
                let response_error = response.and_then(|response| response.get("error"));
                let details = response.and_then(|response| response.get("incomplete_details"));
                let details_reason = details.and_then(|details| details.get("reason"));
                let message = if response_error.is_some_and(js_truthy) {
                    let code = error_detail(response_error, "code", "unknown");
                    let message = error_detail(response_error, "message", "no message");
                    format!("{code}: {message}")
                } else if details_reason.is_some_and(js_truthy) {
                    format!("incomplete: {}", template(details_reason))
                } else {
                    "Unknown error (no error details in response)".to_owned()
                };
                return Err(error(message));
            }
            Some(EventType::Done | EventType::CodexRateLimits) | None => {}
        }
        Ok(())
    }

    fn handle_output_item_done(
        &mut self,
        key: &str,
        kind: ItemType,
        item: &JsonValue,
    ) -> Result<(), Thrown> {
        let Some(content_index) = self
            .output_slots
            .get(key)
            .copied()
            .or_else(|| self.create_slot(key.to_owned(), kind, item))
        else {
            return Ok(());
        };
        match (kind, &mut self.output.content[content_index]) {
            (ItemType::Reasoning, AssistantContentBlock::Thinking(block)) => {
                let summary = join_parts(item.get("summary"), "\n\n", |_| "text");
                let text = if summary.is_empty() {
                    join_parts(item.get("content"), "\n\n", |_| "text")
                } else {
                    summary
                };
                if !text.is_empty() {
                    block.thinking = text.into();
                }
                block.thinking_signature = Some(json_stringify(item));
                let content = block.thinking.to_string();
                self.reasoning_blocks_by_id
                    .insert(template(item.get("id")), content_index);
                self.emit(|partial| AssistantMessageEvent::ThinkingEnd {
                    content_index,
                    content,
                    partial,
                });
            }
            (ItemType::Message, AssistantContentBlock::Text(block)) => {
                let content = join_parts(item.get("content"), "", |part| {
                    if wire_type(part) == Some(PartType::OutputText) {
                        "text"
                    } else {
                        "refusal"
                    }
                });
                block.text = Arc::from(content.as_str());
                block.text_signature =
                    Some(encode_text_signature(item.get("id"), item.get("phase")));
                self.emit(|partial| AssistantMessageEvent::TextEnd {
                    content_index,
                    content,
                    partial,
                });
            }
            (
                ItemType::FunctionCall | ItemType::CustomToolCall,
                AssistantContentBlock::ToolCall(block),
            ) => {
                match (kind, self.scratch.get_mut(&content_index)) {
                    (ItemType::FunctionCall, Some(ToolScratch::Function { partial, parse })) => {
                        let source = item.get("arguments").filter(|value| js_truthy(value));
                        // A final parse already represents the same text. A delta,
                        // even an empty one, leaves a streaming preview instead.
                        if *parse == ArgumentParse::Pending
                            || source.is_some_and(|value| value.as_str() != Some(partial.as_str()))
                        {
                            let source = source.map(js_to_string);
                            block.arguments = parse_tool_call_arguments(Some(
                                source.as_deref().unwrap_or(partial),
                            ));
                        }
                    }
                    (ItemType::CustomToolCall, Some(ToolScratch::Custom(custom))) => {
                        let input = item
                            .get("input")
                            .filter(|input| !input.is_null())
                            .map_or_else(|| custom.current(block).to_owned(), js_to_string);
                        let delta = custom.append(block, input, GrammarInputClose::Close)?;
                        self.push_tool_call_delta(content_index, delta);
                    }
                    _ => return Ok(()),
                }
                // Emit a custom tool's closing delta before applying its final namespace.
                self.scratch.remove(&content_index);
                let AssistantContentBlock::ToolCall(block) =
                    &mut self.output.content[content_index]
                else {
                    return Ok(());
                };
                if let Some(namespace) = item.get("namespace").and_then(JsonValue::as_str) {
                    block.namespace = Some(namespace.to_owned());
                }
                let tool_call = block.clone();
                self.emit(|partial| AssistantMessageEvent::ToolCallEnd {
                    content_index,
                    tool_call,
                    partial,
                });
            }
            _ => return Ok(()),
        }
        self.output_slots.remove(key);
        Ok(())
    }

    pub(in crate::api) fn finish(self) -> Result<(), Thrown> {
        if !self.saw_terminal_response_event {
            return Err(error(
                "OpenAI Responses stream ended before a terminal response event",
            ));
        }
        // The agent runs every tool call in the final message. Refuse to hand over
        // calls whose output_item.done never arrived: their arguments may be cut
        // off or mixed up, e.g. when a non-compliant server omits output_index.
        // Finished calls have their scratch buffers removed.
        if self.output.stop_reason == StopReason::ToolUse {
            for (index, block) in self.output.content.iter().enumerate() {
                let AssistantContentBlock::ToolCall(tool_call) = block else {
                    continue;
                };
                if self.scratch.contains_key(&index) {
                    return Err(error(format!(
                        "OpenAI Responses stream completed with an unfinished tool call: {} ({})",
                        tool_call.name, tool_call.id
                    )));
                }
            }
        }
        Ok(())
    }
}

/// A token count from a JS number (non-negative integers in practice).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Saturating JS-number → count.
fn to_count(value: f64) -> u64 {
    if value.is_finite() && value > 0.0 {
        value as u64
    } else {
        0
    }
}

struct MappedStop {
    stop_reason: StopReason,
    error_message: Option<String>,
}

/// TS `mapStopReason`.
fn map_stop_reason(
    status: Option<&str>,
    incomplete_reason: Option<&str>,
) -> Result<MappedStop, Thrown> {
    let stop = |stop_reason| MappedStop {
        stop_reason,
        error_message: None,
    };
    let Some(status) = status else {
        return Ok(stop(StopReason::Stop));
    };
    Ok(match status {
        // "in_progress" and "queued" are wonky ...
        "completed" | "in_progress" | "queued" => stop(StopReason::Stop),
        "incomplete" => {
            if incomplete_reason == Some("max_output_tokens") {
                stop(StopReason::Length)
            } else {
                MappedStop {
                    stop_reason: StopReason::Error,
                    error_message: Some(incomplete_reason.map_or_else(
                        || "Response incomplete without a provider reason".to_owned(),
                        |reason| format!("Response incomplete: {reason}"),
                    )),
                }
            }
        }
        "failed" | "cancelled" => stop(StopReason::Error),
        other => return Err(error(format!("Unhandled stop reason: {other}"))),
    })
}

/// TS `processResponsesStream`. Errors of `events` propagate unchanged.
///
/// # Errors
///
/// What TS throws: stream errors, `error` / `response.failed` events, a
/// stream without terminal response event, unfinished tool calls, callback
/// failures.
pub async fn process_responses_stream<S>(
    events: S,
    output: &mut AssistantMessage,
    stream: &AssistantMessageEventStream,
    model: &Model,
    options: &OpenAIResponsesStreamOptions,
) -> Result<(), Thrown>
where
    S: Stream<Item = Result<JsonValue, Thrown>> + Send,
{
    let mut processor = Processor::new(output, stream, model, options);
    let mut events = std::pin::pin!(events);
    while let Some(event) = events.next().await {
        let event = event?;
        if let Some(observer) = &options.on_provider_stream_event {
            observer(&event, model).await?;
        }
        processor.handle_event(wire_type(&event), &event)?;
    }
    processor.finish()
}
