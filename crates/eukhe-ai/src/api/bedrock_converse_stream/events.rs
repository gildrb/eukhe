//! Converse stream event handling: content-block start/delta/stop, usage
//! metadata, and the streaming scratch state of each block. Section of the
//! port of `api/bedrock-converse-stream.ts`.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use eukhe_types::pi_ai::{
    AssistantContentBlock, AssistantMessage, AssistantMessageEvent, JsonObject, JsonValue, Model,
    Partial, TextContent, ThinkingContent, ToolCall,
};
use std::sync::Arc;

use crate::models::calculate_cost;
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::js::{js_to_string, js_truthy};
use crate::utils::json_parse::{parse_streaming_json_object, parse_tool_call_arguments};

/// Matches the placeholder the Anthropic API path uses for redacted thinking.
pub(crate) const REDACTED_THINKING_PLACEHOLDER: &str = "[Reasoning redacted]";

/// The streaming scratch fields TS keeps on each content block (TS `Block`):
/// the provider block index, the tool-call `partialJson` buffer, and the
/// encrypted reasoning chunks. Never part of the persisted message.
#[derive(Debug, Default)]
struct BlockScratch {
    /// `block.index`; `None` once deleted (or created from an absent index).
    index: Option<JsonValue>,
    partial_json: String,
    redacted_bytes: Vec<u8>,
}

impl BlockScratch {
    /// Encode the buffered encrypted reasoning and drop the buffer, both
    /// on a block stop and when the stream ends without one.
    fn flush_redacted_content(&mut self, block: &mut ThinkingContent) {
        if !self.redacted_bytes.is_empty() {
            block.thinking_signature =
                Some(STANDARD.encode(std::mem::take(&mut self.redacted_bytes)));
        }
    }
}

/// The scratch state parallel to `output.content`.
#[derive(Debug, Default)]
pub(crate) struct StreamBlocks {
    scratch: Vec<BlockScratch>,
}

/// JS `===` between two optional JSON values (`undefined` when `None`).
fn strict_equals(left: Option<&JsonValue>, right: Option<&JsonValue>) -> bool {
    match (left, right) {
        // Different frames never share a JS object identity.
        (Some(JsonValue::Array(_) | JsonValue::Object(_)), _) => false,
        (Some(JsonValue::Number(left)), Some(JsonValue::Number(right))) => {
            left.as_f64() == right.as_f64()
        }
        _ => left == right,
    }
}

/// JS `value && String(value)` for a string-typed member.
fn truthy_string(value: Option<&JsonValue>) -> Option<String> {
    value.filter(|value| js_truthy(value)).map(js_to_string)
}

/// JS `value || 0` for a token count.
// Token counts are integral JS numbers far below 2^53.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn count_or_zero(value: Option<&JsonValue>) -> u64 {
    value
        .and_then(|value| {
            value.as_u64().or_else(|| {
                value
                    .as_f64()
                    .filter(|n| n.is_finite() && *n > 0.0)
                    .map(|n| n as u64)
            })
        })
        .unwrap_or(0)
}

/// The blob bytes of a validated base64 member (the SDK's `Uint8Array`).
fn blob_bytes(value: Option<&JsonValue>) -> Vec<u8> {
    value
        .and_then(JsonValue::as_str)
        .and_then(|text| STANDARD.decode(text).ok())
        .unwrap_or_default()
}

impl StreamBlocks {
    fn find(&self, index: Option<&JsonValue>) -> Option<usize> {
        self.scratch
            .iter()
            .position(|block| strict_equals(block.index.as_ref(), index))
    }

    fn start(
        &mut self,
        output: &mut AssistantMessage,
        stream: &AssistantMessageEventStream,
        index: Option<&JsonValue>,
        block: AssistantContentBlock,
        event: impl FnOnce(usize, Partial) -> AssistantMessageEvent,
    ) -> usize {
        let content_index = output.content.len();
        output.content.push(block);
        self.scratch.push(BlockScratch {
            index: index.cloned(),
            ..BlockScratch::default()
        });
        stream.push_partial(output, |partial| event(content_index, partial));
        content_index
    }

    /// TS `handleContentBlockStart`.
    pub(crate) fn handle_content_block_start(
        &mut self,
        event: &JsonObject,
        output: &mut AssistantMessage,
        stream: &AssistantMessageEventStream,
    ) {
        let index = event.get("contentBlockIndex");
        let Some(tool_use) = event
            .get("start")
            .and_then(|start| start.get("toolUse"))
            .filter(|tool_use| js_truthy(tool_use))
        else {
            return;
        };
        self.start(
            output,
            stream,
            index,
            AssistantContentBlock::ToolCall(ToolCall {
                id: truthy_string(tool_use.get("toolUseId")).unwrap_or_default(),
                name: truthy_string(tool_use.get("name")).unwrap_or_default(),
                arguments: JsonObject::new(),
                thought_signature: None,
                namespace: None,
            }),
            |content_index, partial| AssistantMessageEvent::ToolCallStart {
                content_index,
                partial,
            },
        );
    }

    /// TS `handleContentBlockDelta`.
    pub(crate) fn handle_content_block_delta(
        &mut self,
        event: &JsonObject,
        output: &mut AssistantMessage,
        stream: &AssistantMessageEventStream,
    ) {
        let content_block_index = event.get("contentBlockIndex");
        let Some(delta) = event.get("delta") else {
            return;
        };
        let index = self.find(content_block_index);

        if let Some(text) = delta.get("text") {
            // No `contentBlockStart` is sent for text blocks.
            let content_index = index.unwrap_or_else(|| {
                self.start(
                    output,
                    stream,
                    content_block_index,
                    AssistantContentBlock::Text(TextContent::new("")),
                    |content_index, partial| AssistantMessageEvent::TextStart {
                        content_index,
                        partial,
                    },
                )
            });
            if let AssistantContentBlock::Text(block) = &mut output.content[content_index] {
                let text = js_to_string(text);
                block.text = format!("{}{text}", block.text).into();
                stream.push_partial(output, |partial| AssistantMessageEvent::TextDelta {
                    content_index,
                    delta: text,
                    partial,
                });
            }
            return;
        }

        let tool_use = delta.get("toolUse").filter(|tool_use| js_truthy(tool_use));
        if let (Some(tool_use), Some(content_index)) = (tool_use, index) {
            if let AssistantContentBlock::ToolCall(block) = &mut output.content[content_index] {
                let input = truthy_string(tool_use.get("input")).unwrap_or_default();
                let partial_json = &mut self.scratch[content_index].partial_json;
                partial_json.push_str(&input);
                block.arguments = parse_streaming_json_object(Some(partial_json));
                stream.push_partial(output, |partial| AssistantMessageEvent::ToolCallDelta {
                    content_index,
                    delta: input,
                    partial,
                });
                return;
            }
        }

        let Some(reasoning) = delta
            .get("reasoningContent")
            .filter(|reasoning| js_truthy(reasoning))
        else {
            return;
        };
        let content_index = index.unwrap_or_else(|| {
            self.start(
                output,
                stream,
                content_block_index,
                AssistantContentBlock::Thinking(ThinkingContent {
                    thinking: Arc::from(""),
                    thinking_signature: Some(String::new()),
                    redacted: None,
                }),
                |content_index, partial| AssistantMessageEvent::ThinkingStart {
                    content_index,
                    partial,
                },
            )
        });
        self.apply_reasoning(reasoning, content_index, output, stream);
    }

    fn apply_reasoning(
        &mut self,
        reasoning: &JsonValue,
        content_index: usize,
        output: &mut AssistantMessage,
        stream: &AssistantMessageEventStream,
    ) {
        // Publish the text delta before changing its signature or redaction.
        if let Some(text) = reasoning.get("text").filter(|text| js_truthy(text)) {
            let AssistantContentBlock::Thinking(block) = &mut output.content[content_index] else {
                return;
            };
            let text = js_to_string(text);
            block.thinking = format!("{}{text}", block.thinking).into();
            stream.push_partial(output, |partial| AssistantMessageEvent::ThinkingDelta {
                content_index,
                delta: text,
                partial,
            });
        }
        let AssistantContentBlock::Thinking(block) = &mut output.content[content_index] else {
            return;
        };
        let redacted = blob_bytes(reasoning.get("redactedContent"));
        // `thinkingSignature` holds either an Anthropic signature or an
        // opaque redacted payload, never both.
        if block.redacted == Some(true) {
            self.scratch[content_index].redacted_bytes.extend(redacted);
            return;
        }
        if redacted.is_empty() {
            if let Some(signature) = truthy_string(reasoning.get("signature")) {
                block
                    .thinking_signature
                    .get_or_insert_with(String::new)
                    .push_str(&signature);
            }
            return;
        }
        // Encrypted reasoning from non-Anthropic models (e.g. OpenAI
        // GPT-5.6): kept verbatim and replayed on the next turn.
        block.redacted = Some(true);
        block.thinking_signature = Some(String::new());
        block.thinking = format!("{}{REDACTED_THINKING_PLACEHOLDER}", block.thinking).into();
        stream.push_partial(output, |partial| AssistantMessageEvent::ThinkingDelta {
            content_index,
            delta: REDACTED_THINKING_PLACEHOLDER.to_owned(),
            partial,
        });
        self.scratch[content_index].redacted_bytes = redacted;
    }

    /// TS `finalizeStreamingBlock` for every block: strips the scratch state.
    pub(crate) fn finalize(self, output: &mut AssistantMessage) {
        for (mut scratch, block) in self.scratch.into_iter().zip(&mut output.content) {
            if let AssistantContentBlock::Thinking(thinking) = block {
                scratch.flush_redacted_content(thinking);
            }
        }
    }

    /// TS `handleContentBlockStop`.
    pub(crate) fn handle_content_block_stop(
        &mut self,
        event: &JsonObject,
        output: &mut AssistantMessage,
        stream: &AssistantMessageEventStream,
    ) {
        let Some(content_index) = self.find(event.get("contentBlockIndex")) else {
            return;
        };
        let scratch = &mut self.scratch[content_index];
        scratch.index = None;
        match &mut output.content[content_index] {
            AssistantContentBlock::Text(block) => {
                let content = block.text.clone();
                stream.push_partial(output, |partial| AssistantMessageEvent::TextEnd {
                    content_index,
                    content: content.to_string(),
                    partial,
                });
            }
            AssistantContentBlock::Thinking(block) => {
                scratch.flush_redacted_content(block);
                let content = block.thinking.clone();
                stream.push_partial(output, |partial| AssistantMessageEvent::ThinkingEnd {
                    content_index,
                    content: content.to_string(),
                    partial,
                });
            }
            AssistantContentBlock::ToolCall(block) => {
                // Finalize in place and strip the scratch buffer so replay only
                // carries parsed arguments.
                let partial_json = std::mem::take(&mut scratch.partial_json);
                block.arguments = parse_tool_call_arguments(Some(&partial_json));
                let tool_call = block.clone();
                stream.push_partial(output, |partial| AssistantMessageEvent::ToolCallEnd {
                    content_index,
                    tool_call,
                    partial,
                });
            }
        }
    }
}

/// TS `handleMetadata`.
pub(crate) fn handle_metadata(event: &JsonObject, model: &Model, output: &mut AssistantMessage) {
    let Some(usage) = event.get("usage").filter(|usage| js_truthy(usage)) else {
        return;
    };
    output.usage.input = count_or_zero(usage.get("inputTokens"));
    output.usage.output = count_or_zero(usage.get("outputTokens"));
    output.usage.cache_read = count_or_zero(usage.get("cacheReadInputTokens"));
    output.usage.cache_write = count_or_zero(usage.get("cacheWriteInputTokens"));
    output.usage.cache_write_1h =
        usage
            .get("cacheDetails")
            .and_then(JsonValue::as_array)
            .map(|details| {
                details
                    .iter()
                    .filter(|detail| detail.get("ttl").and_then(JsonValue::as_str) == Some("1h"))
                    .map(|detail| count_or_zero(detail.get("inputTokens")))
                    .fold(0_u64, u64::saturating_add)
            });
    let total = count_or_zero(usage.get("totalTokens"));
    output.usage.total_tokens = if total == 0 {
        output.usage.input.saturating_add(output.usage.output)
    } else {
        total
    };
    calculate_cost(model, &mut output.usage);
}
