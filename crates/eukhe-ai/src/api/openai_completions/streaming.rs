//! Chunk-to-event translation of the streaming loop in TS `stream`: block
//! bookkeeping, usage parsing, stop-reason mapping, and the reasoning a
//! model leaked into its content.

mod leaked_thinking;

use std::collections::HashMap;
use std::sync::Arc;

use crate::types::IndexMap;

use super::convert::{
    append_openai_reasoning_detail, is_openai_reasoning_detail, reasoning_signature,
    REASONING_FIELDS,
};
use crate::api::constrained_sampling::{
    append_grammar_tool_input_json_delta, GrammarInputClose, GrammarToolInputJsonBuffer,
};
use crate::models::calculate_cost;
use crate::types::{
    AssistantContentBlock, AssistantMessage, AssistantMessageEvent, JsonValue, Model, Partial,
    PromptProgress, StopReason, TextContent, ThinkingContent, ToolCall, Usage, UsageCost,
};
use crate::utils::diagnostics::{thrown, Thrown};
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::js::{js_truthy, json_stringify};
use crate::utils::json_parse::{parse_streaming_json_object, parse_tool_call_arguments};

use self::leaked_thinking::{LeakedThinkingScanner, Scanned};

/// `customInput` of a streaming custom (grammar) tool call.
#[derive(Debug, Clone)]
struct CustomInput {
    property: String,
    json_buffer: GrammarToolInputJsonBuffer,
}

impl CustomInput {
    /// Validate before publishing new arguments. A provider can switch back
    /// to function arguments mid-call, so the live arguments are authoritative.
    fn append(
        &mut self,
        call: &mut ToolCall,
        input: &str,
        close: GrammarInputClose,
    ) -> Result<Option<String>, Thrown> {
        let current = call
            .arguments
            .get(&self.property)
            .and_then(JsonValue::as_str)
            .unwrap_or_default();
        let next = format!("{current}{input}");
        let delta = append_grammar_tool_input_json_delta(
            &mut self.json_buffer,
            &self.property,
            &next,
            close,
        )
        .map_err(thrown)?;
        call.arguments.clear();
        call.arguments
            .insert(self.property.clone(), JsonValue::String(next));
        Ok(delta)
    }
}

/// The streaming scratch fields TS keeps on a tool-call block
/// (`partialArgs`, `customInput`, `streamIndex`); they never reach events
/// or the final message.
#[derive(Debug, Clone, Default)]
struct ToolScratch {
    partial_args: String,
    custom_input: Option<CustomInput>,
    stream_index: Option<u64>,
}

/// An incoming tool fragment. Function metadata wins over custom metadata,
/// but a missing function name or argument delta can still come from `custom`.
struct ToolDelta<'a> {
    stream_index: Option<u64>,
    id: Option<&'a str>,
    name: &'a str,
    custom_only: bool,
    arguments: Option<&'a str>,
    input: Option<&'a str>,
}

fn nonempty(value: Option<&JsonValue>) -> Option<&str> {
    value
        .and_then(JsonValue::as_str)
        .filter(|text| !text.is_empty())
}

impl<'a> ToolDelta<'a> {
    fn parse(call: &'a JsonValue) -> Self {
        let function = call.get("function").filter(|value| js_truthy(value));
        let custom = call.get("custom").filter(|value| js_truthy(value));
        let name = function
            .and_then(|value| value.get("name"))
            .filter(|name| !name.is_null())
            .or_else(|| custom.and_then(|value| value.get("name")))
            .and_then(JsonValue::as_str)
            .unwrap_or_default();
        Self {
            // Match on the bit pattern of the JS number.
            stream_index: call
                .get("index")
                .and_then(JsonValue::as_f64)
                .map(f64::to_bits),
            id: nonempty(call.get("id")),
            name,
            custom_only: custom.is_some() && function.is_none(),
            arguments: nonempty(function.and_then(|value| value.get("arguments"))),
            input: nonempty(custom.and_then(|value| value.get("input"))),
        }
    }
}

/// TS `mapStopReason`.
pub(crate) fn map_stop_reason(reason: &str) -> (StopReason, Option<String>) {
    match reason {
        "stop" | "end" => (StopReason::Stop, None),
        "length" => (StopReason::Length, None),
        "function_call" | "tool_calls" => (StopReason::ToolUse, None),
        other => (
            StopReason::Error,
            Some(format!("Provider finish_reason: {other}")),
        ),
    }
}

/// `value || 0` for a token count.
fn count_or_zero(value: Option<&JsonValue>) -> f64 {
    value
        .and_then(JsonValue::as_f64)
        .filter(|count| !count.is_nan())
        .unwrap_or(0.0)
}

/// `a ?? b ?? ...` over numeric properties.
fn first_count(values: &[Option<&JsonValue>]) -> f64 {
    values
        .iter()
        .find_map(|value| value.filter(|value| !value.is_null()))
        .and_then(JsonValue::as_f64)
        .unwrap_or(0.0)
}

// Token counts are whole JS numbers far below 2^53.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn tokens(value: f64) -> u64 {
    value.max(0.0) as u64
}

/// TS `parseChunkUsage`: cached tokens are cache reads; providers place them
/// in `prompt_tokens_details.cached_tokens` (`OpenAI`/`OpenRouter`),
/// `prompt_cache_hit_tokens` (`DeepSeek`), or top-level `cached_tokens` (Kimi).
/// Cache writes are counted separately and never subtracted from reads.
pub(crate) fn parse_chunk_usage(raw_usage: &JsonValue, model: &Model) -> Usage {
    let details = raw_usage.get("prompt_tokens_details");
    let prompt_tokens = count_or_zero(raw_usage.get("prompt_tokens"));
    let cache_read_tokens = first_count(&[
        details.and_then(|details| details.get("cached_tokens")),
        raw_usage.get("prompt_cache_hit_tokens"),
        raw_usage.get("cached_tokens"),
    ]);
    let cache_write_tokens =
        count_or_zero(details.and_then(|details| details.get("cache_write_tokens")));
    let input = (prompt_tokens - cache_read_tokens - cache_write_tokens).max(0.0);
    // OpenAI completion_tokens already includes reasoning_tokens.
    let output_tokens = count_or_zero(raw_usage.get("completion_tokens"));
    let reasoning = count_or_zero(
        raw_usage
            .get("completion_tokens_details")
            .and_then(|details| details.get("reasoning_tokens")),
    );
    let mut usage = Usage {
        input: tokens(input),
        output: tokens(output_tokens),
        cache_read: tokens(cache_read_tokens),
        cache_write: tokens(cache_write_tokens),
        cache_write_1h: None,
        reasoning: Some(tokens(reasoning)),
        total_tokens: tokens(input + output_tokens + cache_read_tokens + cache_write_tokens),
        cost: UsageCost::default(),
    };
    calculate_cost(model, &mut usage);
    usage
}

/// eukhe addition: llama.cpp `llama-server`'s `prompt_progress` (sent on a
/// stream chunk when the request sets `return_progress`): `total`, `cache`,
/// `processed` (the cached tokens included) and `time_ms`. `None` when
/// `total` or `processed` is missing.
pub(crate) fn parse_prompt_progress(raw: &JsonValue) -> Option<PromptProgress> {
    let count = |key: &str| raw.get(key).and_then(JsonValue::as_f64).map(tokens);
    Some(PromptProgress {
        total: count("total")?,
        cache: count("cache").unwrap_or(0),
        processed: count("processed")?,
        time_ms: count("time_ms").unwrap_or(0),
    })
}

/// Streaming state of one response.
pub(crate) struct StreamState<'a> {
    pub(crate) output: AssistantMessage,
    stream: &'a AssistantMessageEventStream,
    model: &'a Model,
    grammar_tool_input_properties: &'a IndexMap<String, String>,
    text_block: Option<usize>,
    thinking_block: Option<usize>,
    tool_blocks_by_index: HashMap<u64, usize>,
    tool_blocks_by_id: HashMap<String, usize>,
    scratch: HashMap<usize, ToolScratch>,
    /// `reasoning_details` are replay metadata, not user-visible deltas: kept
    /// in memory and serialized once when the thinking block is finalized.
    streamed_reasoning_details: Vec<JsonValue>,
    /// eukhe addition: the `service_tier` the provider reports on its chunks.
    pub(crate) response_service_tier: Option<String>,
    /// Splits reasoning the model leaked into `delta.content` out of the
    /// visible text. Absent on the official `OpenAI` endpoint, which never
    /// leaks.
    leaked_thinking: Option<LeakedThinkingScanner>,
    /// The stream carried a reasoning field: reasoning tags in its content
    /// repeat that reasoning.
    has_reasoning_field: bool,
    /// The leading text block was reasoning behind a template-prefilled
    /// opener: it ended empty, and its text went on as thinking.
    reprojected_leading_text: bool,
}

impl<'a> StreamState<'a> {
    pub(crate) fn new(
        output: AssistantMessage,
        stream: &'a AssistantMessageEventStream,
        model: &'a Model,
        grammar_tool_input_properties: &'a IndexMap<String, String>,
    ) -> Self {
        Self {
            output,
            stream,
            model,
            grammar_tool_input_properties,
            text_block: None,
            thinking_block: None,
            tool_blocks_by_index: HashMap::new(),
            tool_blocks_by_id: HashMap::new(),
            scratch: HashMap::new(),
            streamed_reasoning_details: Vec::new(),
            response_service_tier: None,
            leaked_thinking: (!(model.provider.as_str() == "openai"
                && (model.base_url.is_empty()
                    || url::Url::parse(&model.base_url)
                        .is_ok_and(|url| url.host_str() == Some("api.openai.com")))))
            .then(LeakedThinkingScanner::new),
            has_reasoning_field: false,
            reprojected_leading_text: false,
        }
    }

    /// Push the non-terminal event built around the live partial.
    fn emit(&self, event: impl FnOnce(Partial) -> AssistantMessageEvent) {
        self.stream.push_partial(&self.output, event);
    }

    /// Details are added only after opening the stream's single thinking block.
    pub(crate) fn apply_streamed_reasoning_details(&mut self) {
        if self.streamed_reasoning_details.is_empty() {
            return;
        }
        let details = std::mem::take(&mut self.streamed_reasoning_details);
        if let Some(AssistantContentBlock::Thinking(thinking)) = self
            .thinking_block
            .and_then(|index| self.output.content.get_mut(index))
        {
            thinking.thinking_signature = Some(json_stringify(&JsonValue::Array(details)));
        }
    }
    /// The `start` event.
    pub(crate) fn push_start(&self) {
        self.emit(|partial| AssistantMessageEvent::Start { partial });
    }

    /// Scratch state lives exactly as long as its open tool-call block.
    fn tool_parts(&mut self, index: usize) -> (&mut ToolCall, &mut ToolScratch) {
        let AssistantContentBlock::ToolCall(call) = &mut self.output.content[index] else {
            unreachable!("tool-call bookkeeping only indexes tool-call blocks")
        };
        (call, self.scratch.entry(index).or_default())
    }

    fn ensure_text_block(&mut self) -> usize {
        if let Some(index) = self.text_block {
            return index;
        }
        self.output
            .content
            .push(AssistantContentBlock::Text(TextContent::new("")));
        let index = self.output.content.len() - 1;
        self.text_block = Some(index);
        self.emit(|partial| AssistantMessageEvent::TextStart {
            content_index: index,
            partial,
        });
        index
    }

    fn ensure_thinking_block(&mut self, thinking_signature: Option<&str>) -> usize {
        if let Some(index) = self.thinking_block {
            return index;
        }
        self.output
            .content
            .push(AssistantContentBlock::Thinking(ThinkingContent {
                thinking: Arc::from(""),
                thinking_signature: thinking_signature.map(str::to_owned),
                redacted: None,
            }));
        let index = self.output.content.len() - 1;
        self.thinking_block = Some(index);
        self.emit(|partial| AssistantMessageEvent::ThinkingStart {
            content_index: index,
            partial,
        });
        index
    }

    fn append_text(&mut self, delta: &str) {
        let index = self.ensure_text_block();
        if let AssistantContentBlock::Text(text) = &mut self.output.content[index] {
            text.text = format!("{}{delta}", text.text).into();
        }
        self.emit(|partial| AssistantMessageEvent::TextDelta {
            content_index: index,
            delta: delta.to_owned(),
            partial,
        });
    }

    fn append_thinking(&mut self, thinking_signature: Option<&str>, delta: &str) {
        let index = self.ensure_thinking_block(thinking_signature);
        if let AssistantContentBlock::Thinking(thinking) = &mut self.output.content[index] {
            thinking.thinking = format!("{}{delta}", thinking.thinking).into();
        }
        self.emit(|partial| AssistantMessageEvent::ThinkingDelta {
            content_index: index,
            delta: delta.to_owned(),
            partial,
        });
    }

    /// Content the leaked-reasoning scanner split, in stream order. Leaked
    /// reasoning is unsigned thinking; in a stream that also carries a
    /// reasoning field it repeats the field and is dropped.
    fn append_scanned(&mut self, pieces: Vec<Scanned>) {
        for piece in pieces {
            match piece {
                Scanned::Text(text) => self.append_text(&text),
                Scanned::Thinking(_) if self.has_reasoning_field => {}
                Scanned::Thinking(thinking) => self.append_thinking(None, &thinking),
                // A bare close tag: text that is all the reply so far was
                // reasoning; any other bare close is a stray tag.
                // The stream's blocks only grow, so the text block ends
                // empty and its text goes on as the thinking block.
                Scanned::ImpliedClose => {
                    let [AssistantContentBlock::Text(text)] = self.output.content.as_mut_slice()
                    else {
                        continue;
                    };
                    if text.text.trim().is_empty() {
                        continue;
                    }
                    let reasoning = std::mem::take(&mut text.text);
                    self.text_block = None;
                    self.reprojected_leading_text = true;
                    self.emit(|partial| AssistantMessageEvent::TextEnd {
                        content_index: 0,
                        content: String::new(),
                        partial,
                    });
                    self.append_thinking(None, &reasoning);
                }
            }
        }
    }

    fn ensure_tool_call_block(&mut self, delta: &ToolDelta<'_>) -> usize {
        // The provider index wins over an id; either can arrive late.
        let existing = delta
            .stream_index
            .and_then(|key| self.tool_blocks_by_index.get(&key))
            .or_else(|| delta.id.and_then(|id| self.tool_blocks_by_id.get(id)))
            .copied();
        let index = existing.unwrap_or_else(|| {
            self.output
                .content
                .push(AssistantContentBlock::ToolCall(ToolCall::default()));
            self.output.content.len() - 1
        });
        let properties = self.grammar_tool_input_properties;
        let (call, scratch) = self.tool_parts(index);
        if call.name.is_empty() {
            delta.name.clone_into(&mut call.name);
        }
        if call.id.is_empty() {
            delta.id.unwrap_or_default().clone_into(&mut call.id);
        }
        if delta.custom_only && scratch.custom_input.is_none() {
            // Keep invented tools' input under the default property.
            let property = properties
                .get(&call.name)
                .cloned()
                .unwrap_or_else(|| "input".to_owned());
            call.arguments.clear();
            call.arguments
                .insert(property.clone(), JsonValue::String(String::new()));
            scratch.custom_input = Some(CustomInput {
                property,
                json_buffer: GrammarToolInputJsonBuffer::default(),
            });
            scratch.partial_args.clear();
        }
        if let Some(key) = delta
            .stream_index
            .filter(|_| scratch.stream_index.is_none())
        {
            scratch.stream_index = Some(key);
            self.tool_blocks_by_index.insert(key, index);
        }
        if let Some(id) = delta.id {
            self.tool_blocks_by_id.insert(id.to_owned(), index);
        }
        if existing.is_none() {
            self.emit(|partial| AssistantMessageEvent::ToolCallStart {
                content_index: index,
                partial,
            });
        }
        index
    }

    /// One parsed chunk of the provider stream.
    ///
    /// # Errors
    ///
    /// Grammar tool input that changed non-monotonically.
    // One linear body mirroring the TS chunk loop.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn handle_chunk(&mut self, chunk: &JsonValue) -> Result<(), Thrown> {
        let Some(chunk) = chunk.as_object() else {
            return Ok(());
        };

        // Each chunk of a streamed completion carries the same id.
        if self.output.response_id.as_deref().is_none_or(str::is_empty) {
            if let Some(id) = chunk.get("id").and_then(JsonValue::as_str) {
                self.output.response_id = Some(id.to_owned());
            }
        }
        if let Some(chunk_model) = chunk.get("model").and_then(JsonValue::as_str) {
            if !chunk_model.is_empty()
                && chunk_model != self.model.id.as_ref()
                && self
                    .output
                    .response_model
                    .as_deref()
                    .is_none_or(str::is_empty)
            {
                self.output.response_model = Some(chunk_model.to_owned());
            }
        }
        // eukhe addition: remember the tier that served the request.
        if let Some(service_tier) = chunk.get("service_tier").and_then(JsonValue::as_str) {
            self.response_service_tier = Some(service_tier.to_owned());
        }
        let chunk_usage = chunk.get("usage").filter(|usage| js_truthy(usage));
        if let Some(usage) = chunk_usage {
            self.output.usage = parse_chunk_usage(usage, self.model);
        }
        // eukhe addition: llama.cpp prompt progress, before the first token.
        if let Some(progress) = chunk.get("prompt_progress").and_then(parse_prompt_progress) {
            self.emit(|partial| AssistantMessageEvent::PromptProgress { progress, partial });
        }

        let Some(choice) = chunk
            .get("choices")
            .and_then(JsonValue::as_array)
            .and_then(|choices| choices.first())
            .filter(|choice| js_truthy(choice))
        else {
            return Ok(());
        };

        // Fallback: some providers (e.g., Moonshot) return usage in
        // choice.usage instead of the standard chunk.usage.
        if chunk_usage.is_none() {
            if let Some(usage) = choice.get("usage").filter(|usage| js_truthy(usage)) {
                self.output.usage = parse_chunk_usage(usage, self.model);
            }
        }

        if let Some(finish_reason) = nonempty(choice.get("finish_reason")) {
            self.output.raw_stop_reason = Some(finish_reason.to_owned());
            let (stop_reason, error_message) = map_stop_reason(finish_reason);
            self.output.stop_reason = stop_reason;
            if let Some(error_message) = error_message {
                self.output.error_message = Some(error_message);
            }
        }

        let Some(delta) = choice.get("delta").filter(|delta| js_truthy(delta)) else {
            return Ok(());
        };

        // Some endpoints return reasoning in reasoning_content (llama.cpp) or
        // reasoning; use the first non-empty field to avoid duplication.
        let reasoning = REASONING_FIELDS
            .into_iter()
            .find_map(|field| nonempty(delta.get(field)).map(|value| (field, value)));
        self.has_reasoning_field |= reasoning.is_some();

        if let Some(content) = nonempty(delta.get("content")) {
            match &mut self.leaked_thinking {
                Some(scanner) => {
                    let pieces = scanner.feed(content);
                    self.append_scanned(pieces);
                }
                None => self.append_text(content),
            }
        }

        if let Some((field, reasoning_delta)) = reasoning {
            self.append_thinking(
                Some(reasoning_signature(self.model, field)),
                reasoning_delta,
            );
        }

        if let Some(tool_calls) = delta.get("tool_calls").and_then(JsonValue::as_array) {
            for tool_call in tool_calls {
                self.handle_tool_call_delta(&ToolDelta::parse(tool_call))?;
            }
        }

        if let Some(reasoning_details) =
            delta.get("reasoning_details").and_then(JsonValue::as_array)
        {
            for detail in reasoning_details {
                if !is_openai_reasoning_detail(detail) {
                    continue;
                }
                self.ensure_thinking_block(Some(""));
                // Keep provider replay data in the signature slot. OpenRouter
                // streams reasoning_details as deltas: consecutive
                // text/summary deltas merge; encrypted entries stay discrete.
                append_openai_reasoning_detail(&mut self.streamed_reasoning_details, detail);
            }
        }
        Ok(())
    }

    fn handle_tool_call_delta(&mut self, fragment: &ToolDelta<'_>) -> Result<(), Thrown> {
        let index = self.ensure_tool_call_block(fragment);
        let (call, scratch) = self.tool_parts(index);
        let delta = if let Some(arguments) = fragment.arguments {
            scratch.partial_args.push_str(arguments);
            call.arguments = parse_streaming_json_object(Some(&scratch.partial_args));
            arguments.to_owned()
        } else if let (Some(custom), Some(input)) = (&mut scratch.custom_input, fragment.input) {
            custom
                .append(call, input, GrammarInputClose::KeepOpen)?
                .unwrap_or_default()
        } else {
            String::new()
        };
        self.emit(|partial| AssistantMessageEvent::ToolCallDelta {
            content_index: index,
            delta,
            partial,
        });
        Ok(())
    }

    /// TS `finishBlock` over every block, in order.
    ///
    /// # Errors
    ///
    /// Grammar tool input that changed after it was closed.
    pub(crate) fn finish_blocks(&mut self) -> Result<(), Thrown> {
        // The content the scanner held back: a tail that could have grown
        // into a reasoning tag, an unterminated reasoning section.
        if let Some(scanner) = &mut self.leaked_thinking {
            let pieces = scanner.flush();
            self.append_scanned(pieces);
        }
        for index in 0..self.output.content.len() {
            match &self.output.content[index] {
                // The re-projected leading text block already ended.
                AssistantContentBlock::Text(_) if index == 0 && self.reprojected_leading_text => {}
                AssistantContentBlock::Text(text) => {
                    let content = text.text.clone();
                    self.emit(|partial| AssistantMessageEvent::TextEnd {
                        content_index: index,
                        content: content.to_string(),
                        partial,
                    });
                }
                AssistantContentBlock::Thinking(thinking) => {
                    let content = thinking.thinking.clone();
                    self.apply_streamed_reasoning_details();
                    self.emit(|partial| AssistantMessageEvent::ThinkingEnd {
                        content_index: index,
                        content: content.to_string(),
                        partial,
                    });
                }
                AssistantContentBlock::ToolCall(_) => {
                    let (call, scratch) = self.tool_parts(index);
                    let closing = if let Some(custom) = &mut scratch.custom_input {
                        custom.append(call, "", GrammarInputClose::Close)?
                    } else {
                        call.arguments = parse_tool_call_arguments(Some(&scratch.partial_args));
                        None
                    };
                    let tool_call = call.clone();
                    self.scratch.remove(&index);
                    if let Some(delta) = closing {
                        self.emit(|partial| AssistantMessageEvent::ToolCallDelta {
                            content_index: index,
                            delta,
                            partial,
                        });
                    }
                    self.emit(|partial| AssistantMessageEvent::ToolCallEnd {
                        content_index: index,
                        tool_call,
                        partial,
                    });
                }
            }
        }
        // The settled message holds no trace of the re-projected block.
        if self.reprojected_leading_text {
            self.output.content.remove(0);
        }
        Ok(())
    }
}
