//! Request construction: TS `getCacheControl`, `getBetaFeatures`,
//! `buildParams`, `convertMessages`, the per-message effort plan,
//! `convertTools`, and the content/tool helpers they use.

use std::borrow::{Borrow, Cow};
use std::collections::HashSet;

use eukhe_types::pi_ai::{
    AnthropicDisabledThinking, AssistantContentBlock, CacheRetention, ContentBlockText, JsonObject,
    JsonValue, Message, Model, ModelThinkingLevel, ProviderEnv, ThinkingLevel, Tool,
    ToolResultMessage, UserContent, UserContentBlock,
};
use serde_json::json;

use super::tags::{BlockType, Role, ThinkingType};
use super::{
    adaptive_only_thinking, billing, get_anthropic_compat, model_compat, supports_mid_convo_effort,
    AnthropicOptions, AnthropicToolChoice, ADAPTIVE_TAG_EFFORT, CLAUDE_CODE_SYSTEM_PROMPT,
};
use crate::api::cache_breakpoints::{
    has_assistant_cache_breakpoint, has_cache_breakpoint, placed_marks,
};
use crate::api::constrained_sampling::{
    get_json_schema_tool_parameters, StrictPlan, StrictSupport, StrictToolParameters,
};
use crate::api::simple_options::thinking_budget_for_level;
use crate::api::tool_result_content::sent_blocks;
use crate::api::transform_messages::transform_messages;
use crate::models::{adaptive_thinking, thinking_level_map};
use crate::quirks::Quirks;
use crate::utils::diagnostics::Thrown;
use crate::utils::js::js_trim;
use crate::utils::sanitize_unicode::sanitize_surrogates;
use crate::utils::text::{render_system_message_update, split_system_prompt};
use crate::utils::transcript::{get_current_tools, get_initial_system_message};
use crate::utils::wire_type::{wire_tag, wire_type};

const FINE_GRAINED_TOOL_STREAMING_BETA: &str = "fine-grained-tool-streaming-2025-05-14";
const INTERLEAVED_THINKING_BETA: &str = "interleaved-thinking-2025-05-14";
const SERVER_SIDE_FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
const MID_CONVERSATION_OUTPUT_CONFIG_BETA: &str = "mid-conversation-output-config-2026-07-01";
const THINKING_BINDING_CONTROLS_BETA: &str = "thinking-binding-controls-2026-08-01";
const INLINE_TOOLS_BETA: &str = "inline-tools-2026-09-15";
/// The header a caller sets beta features with, on the model and on the request.
const ANTHROPIC_BETA_HEADER: &str = "anthropic-beta";

/// Claude Code 2.x tool names (canonical casing).
const CLAUDE_CODE_TOOLS: [&str; 17] = [
    "Read",
    "Write",
    "Edit",
    "Bash",
    "Grep",
    "Glob",
    "AskUserQuestion",
    "EnterPlanMode",
    "ExitPlanMode",
    "KillShell",
    "NotebookEdit",
    "Skill",
    "Task",
    "TaskOutput",
    "TodoWrite",
    "WebFetch",
    "WebSearch",
];

/// TS `toClaudeCodeName`: CC canonical casing when the name matches
/// case-insensitively.
pub(crate) fn to_claude_code_name(name: &str) -> String {
    let lower = name.to_lowercase();
    CLAUDE_CODE_TOOLS
        .iter()
        .copied()
        .find(|tool| tool.to_lowercase() == lower)
        .unwrap_or(name)
        .to_owned()
}

/// TS `fromClaudeCodeName`.
pub(crate) fn from_claude_code_name(name: &str, tools: &[Tool]) -> String {
    let lower = name.to_lowercase();
    tools
        .iter()
        .find(|tool| tool.name.to_lowercase() == lower)
        .map_or(name, |tool| tool.name.as_str())
        .to_owned()
}

/// The tool name a request sends: [CC]'s canonical casing for an OAuth
/// token, the name as written otherwise.
fn wire_tool_name(name: &str, is_oauth_token: bool) -> String {
    if is_oauth_token {
        to_claude_code_name(name)
    } else {
        name.to_owned()
    }
}

/// The effort a request may send: an empty effort sends none.
fn requested_effort(options: &AnthropicOptions) -> Option<&str> {
    options
        .effort
        .as_deref()
        .filter(|effort| !effort.is_empty())
}

/// TS `getCacheControl(...).cacheControl`.
fn get_cache_control(
    model: &Model,
    cache_retention: Option<CacheRetention>,
    env: Option<&ProviderEnv>,
) -> Option<JsonValue> {
    let retention = crate::api::resolve_cache_retention(cache_retention, env);
    match retention {
        CacheRetention::None => None,
        CacheRetention::Long if get_anthropic_compat(model).supports_long_cache_retention => {
            Some(json!({ "type": "ephemeral", "ttl": "1h" }))
        }
        CacheRetention::Long | CacheRetention::Short => Some(json!({ "type": "ephemeral" })),
    }
}

/// TS `normalizeToolCallId`: Anthropic's id pattern and 64-char limit.
pub(crate) fn normalize_tool_call_id(id: &str) -> String {
    let replaced: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    // Non-ASCII chars became `_`, so code units equal chars here except for
    // astral chars, which JS replaces per surrogate (two `_`).
    id.chars()
        .zip(replaced.chars())
        .flat_map(|(original, replaced)| std::iter::repeat_n(replaced, original.len_utf16()))
        .take(64)
        .collect()
}

fn image_block(data: &str, mime_type: &str) -> JsonValue {
    json!({
        "type": "image",
        "source": { "type": "base64", "media_type": mime_type, "data": data },
    })
}

/// Attaches the request's `cache_control` mark to `block` when the request
/// marks it: a block carries the mark exactly when `marked`.
fn mark_cache_control(block: &mut JsonValue, cache_control: Option<&JsonValue>, marked: bool) {
    if let Some(cache_control) = cache_control.filter(|_| marked) {
        block["cache_control"] = cache_control.clone();
    }
}

/// TS `convertContentBlocks`.
fn convert_content_blocks<B: Borrow<UserContentBlock>>(content: &[B]) -> JsonValue {
    let has_images = content
        .iter()
        .any(|block| matches!(block.borrow(), UserContentBlock::Image(_)));
    if !has_images {
        // No image block is there, so every block is text and the texts join
        // into one string.
        let text: Vec<&str> = content
            .iter()
            .filter_map(|block| block.borrow().text_block())
            .collect();
        return JsonValue::String(sanitize_surrogates(&text.join("\n")).into_owned());
    }
    let mut blocks: Vec<JsonValue> = content
        .iter()
        .map(|block| match block.borrow() {
            UserContentBlock::Text(text) => {
                json!({ "type": "text", "text": sanitize_surrogates(&text.text) })
            }
            UserContentBlock::Image(image) => image_block(&image.data, &image.mime_type),
        })
        .collect();
    let has_text = content
        .iter()
        .any(|block| block.borrow().text_block().is_some());
    if !has_text {
        blocks.insert(0, json!({ "type": "text", "text": "(see attached image)" }));
    }
    JsonValue::Array(blocks)
}

/// TS `convertToolResult`. eukhe addition: the blocks sent are the
/// compiled core's ([`sent_blocks`]): an error result's images go as text
/// lines, as Anthropic takes only text in a `tool_result` marked
/// `is_error` (a 400 otherwise, and the result stays in the transcript for
/// every later request).
fn convert_tool_result(message: &ToolResultMessage) -> JsonValue {
    json!({
        "type": "tool_result",
        "tool_use_id": message.tool_call_id,
        "content": convert_content_blocks(&sent_blocks(&message.content, message.is_error)),
        "is_error": message.is_error,
    })
}

/// TS `isAnthropicEffort`.
pub(crate) fn is_anthropic_effort(value: &str) -> bool {
    matches!(
        ThinkingLevel::parse(value),
        Some(
            ThinkingLevel::Low
                | ThinkingLevel::Medium
                | ThinkingLevel::High
                | ThinkingLevel::Xhigh
                | ThinkingLevel::Max
        )
    )
}

/// What a reply of a per-message-effort model records in
/// `providerThinkingLevel` when its request left no effort in force;
/// otherwise it records the effort.
pub(crate) const NO_EFFORT: &str = "none";

/// A reply of the managed provider whose request recorded its effort
/// controls: its wire index and the effort it left in force (`None`: none).
type EffortRecord = (usize, Option<String>);

/// TS `ConvertedAnthropicMessages`.
struct ConvertedMessages {
    messages: Vec<JsonValue>,
    assistant_levels: Vec<EffortRecord>,
}

/// Settings of [`convert_messages`].
struct ConvertSettings<'a> {
    is_oauth_token: bool,
    cache_control: Option<&'a JsonValue>,
    allow_empty_signature: bool,
    managed_provider: Option<&'a str>,
    /// Native tool changes: converts `tool_addition` definitions.
    native_tools: Option<NativeTools<'a>>,
}

#[derive(Clone, Copy)]
struct NativeTools<'a> {
    supports_eager_tool_input_streaming: bool,
    strict: &'a StrictPlan,
}

fn is_blank(text: &str) -> bool {
    js_trim(text).is_empty()
}

#[allow(clippy::too_many_lines)] // 1:1 port of the TS `convertMessages` body.
/// TS `convertMessages`. eukhe addition: user and assistant text blocks with
/// a `cache_breakpoint` carry the request's `cache_control` mark.
fn convert_messages(
    transformed: &[Message],
    settings: &ConvertSettings<'_>,
) -> Result<ConvertedMessages, Thrown> {
    let mut params: Vec<JsonValue> = Vec::new();
    let mut assistant_levels: Vec<EffortRecord> = Vec::new();
    let mut pending_system: Vec<JsonValue> = Vec::new();
    let mut index = 0;
    while index < transformed.len() {
        match &transformed[index] {
            Message::System(message) => {
                let text = render_system_message_update(message);
                let mut blocks: Vec<JsonValue> = Vec::new();
                if !text.is_empty() {
                    blocks.push(json!({ "type": "text", "text": sanitize_surrogates(&text) }));
                }
                if let Some(native) = settings.native_tools {
                    let added = message.tools_added.as_deref().unwrap_or_default();
                    let redefined: HashSet<&str> =
                        added.iter().map(|tool| tool.name.as_str()).collect();
                    for tool in message.tools_removed.iter().flatten() {
                        if redefined.contains(tool.name.as_str()) {
                            continue;
                        }
                        let name = wire_tool_name(&tool.name, settings.is_oauth_token);
                        blocks.push(json!({
                            "type": "tool_removal",
                            "tool": { "type": "tool_reference", "name": name },
                        }));
                    }
                    for definition in convert_tools(
                        added,
                        settings.is_oauth_token,
                        native.supports_eager_tool_input_streaming,
                        native.strict,
                        None,
                    )? {
                        blocks.push(json!({
                            "type": "tool_addition",
                            "tool": { "type": "tool_definition", "definition": definition },
                        }));
                    }
                }
                if !blocks.is_empty() {
                    pending_system.push(json!({ "role": "system", "content": blocks }));
                }
            }
            Message::User(message) => match &message.content {
                UserContent::Text(text) => {
                    if !is_blank(text) {
                        params
                            .push(json!({ "role": "user", "content": sanitize_surrogates(text) }));
                    }
                }
                UserContent::Blocks(items) => {
                    // A blank text block is no block at all.
                    let blocks: Vec<JsonValue> = items
                        .iter()
                        .filter(|item| {
                            !matches!(item, UserContentBlock::Text(text) if is_blank(&text.text))
                        })
                        .map(|item| match item {
                            UserContentBlock::Text(text) => {
                                let mut block =
                                    json!({ "type": "text", "text": sanitize_surrogates(&text.text) });
                                mark_cache_control(
                                    &mut block,
                                    settings.cache_control,
                                    has_cache_breakpoint(item),
                                );
                                block
                            }
                            UserContentBlock::Image(image) => {
                                image_block(&image.data, &image.mime_type)
                            }
                        })
                        .collect();
                    if !blocks.is_empty() {
                        params.push(json!({ "role": "user", "content": blocks }));
                    }
                }
            },
            Message::Assistant(message) => {
                params.append(&mut pending_system);
                let mut blocks: Vec<JsonValue> = Vec::new();
                for block in &message.content {
                    match block {
                        AssistantContentBlock::Text(text) => {
                            if is_blank(&text.text) {
                                continue;
                            }
                            let mut text_block =
                                json!({ "type": "text", "text": sanitize_surrogates(&text.text) });
                            mark_cache_control(
                                &mut text_block,
                                settings.cache_control,
                                has_assistant_cache_breakpoint(block),
                            );
                            blocks.push(text_block);
                        }
                        AssistantContentBlock::Thinking(thinking) => {
                            if thinking.redacted == Some(true) {
                                // TS `data: block.thinkingSignature!`; an
                                // absent signature serializes as no key.
                                let mut redacted = json!({ "type": "redacted_thinking" });
                                if let Some(signature) = &thinking.thinking_signature {
                                    redacted["data"] = JsonValue::String(signature.clone());
                                }
                                blocks.push(redacted);
                                continue;
                            }
                            let signature = thinking
                                .thinking_signature
                                .as_deref()
                                .filter(|signature| !is_blank(signature));
                            if is_blank(&thinking.thinking) && signature.is_none() {
                                continue;
                            }
                            let text = sanitize_surrogates(&thinking.thinking);
                            // Where the model takes an empty signature, the
                            // two signed cases are one block: the signature to
                            // send is the block's, or the empty one.
                            let empty_signature = settings.allow_empty_signature.then_some("");
                            let signature = signature.or(empty_signature);
                            blocks.push(match signature {
                                Some(signature) => json!({
                                    "type": "thinking", "thinking": text, "signature": signature,
                                }),
                                None => json!({ "type": "text", "text": text }),
                            });
                        }
                        AssistantContentBlock::ToolCall(call) => {
                            let name = wire_tool_name(&call.name, settings.is_oauth_token);
                            blocks.push(json!({
                                "type": "tool_use",
                                "id": call.id,
                                "name": name,
                                "input": call.arguments,
                            }));
                        }
                    }
                }
                if blocks.is_empty() {
                    index += 1;
                    continue;
                }
                let message_index = params.len();
                params.push(json!({ "role": "assistant", "content": blocks }));
                // What this reply records: the managed provider's request
                // effort, or [`NO_EFFORT`] when the request left none.
                let managed_level = message
                    .provider_thinking_level
                    .as_deref()
                    .filter(|_| message.api.as_str() == "anthropic-messages")
                    .filter(|_| settings.managed_provider == Some(message.provider.as_str()));
                if let Some(level) = managed_level.filter(|level| is_anthropic_effort(level)) {
                    assistant_levels.push((message_index, Some(level.to_owned())));
                } else if managed_level == Some(NO_EFFORT) {
                    assistant_levels.push((message_index, None));
                }
            }
            Message::ToolResult(_) => {
                let mut results: Vec<JsonValue> = Vec::new();
                while let Some(Message::ToolResult(result)) = transformed.get(index) {
                    results.push(convert_tool_result(result));
                    index += 1;
                }
                params.push(json!({ "role": "user", "content": results }));
                continue;
            }
        }
        index += 1;
    }
    params.append(&mut pending_system);

    if let (Some(cache_control), Some(last)) = (settings.cache_control, params.last_mut()) {
        if matches!(wire_tag(last, "role"), Some(Role::User | Role::System)) {
            match last.get_mut("content") {
                Some(JsonValue::Array(blocks)) => {
                    if let Some(block) = blocks.last_mut() {
                        let marked = matches!(
                            wire_type(block),
                            Some(
                                BlockType::Text
                                    | BlockType::Image
                                    | BlockType::ToolResult
                                    | BlockType::ToolAddition
                                    | BlockType::ToolRemoval
                            )
                        );
                        mark_cache_control(block, Some(cache_control), marked);
                    }
                }
                Some(JsonValue::String(text)) => {
                    let text = std::mem::take(text);
                    last["content"] = json!([
                        { "type": "text", "text": text, "cache_control": cache_control },
                    ]);
                }
                _ => {}
            }
        }
    }

    Ok(ConvertedMessages {
        messages: params,
        assistant_levels,
    })
}

/// The effort plan: the request's effort controls.
struct EffortPlan<'a> {
    /// Top-level `output_config.effort`: byte-stable across a conversation,
    /// the first recorded request's effort, or this request's when none is
    /// recorded.
    top_level: Option<&'a str>,
    /// Per-message effort controls: the wire index each goes before, and
    /// its effort.
    inserts: Vec<(usize, String)>,
    /// The effort in force after this request: what its reply records.
    tail: Option<&'a str>,
}

/// Records one change of the effort in force: an effort other than the one in
/// force inserts its control before `index` and becomes the effort in force.
fn record_effort<'a>(
    tail: &mut Option<&'a str>,
    index: usize,
    effort: &'a str,
    inserts: &mut Vec<(usize, String)>,
) {
    if *tail == Some(effort) {
        return;
    }
    match inserts.iter_mut().find(|(at, _)| *at == index) {
        Some(existing) => effort.clone_into(&mut existing.1),
        None => inserts.push((index, effort.to_owned())),
    }
    *tail = Some(effort);
}

/// Plans the effort controls: top-level effort stays the first
/// recorded request's, every recorded change replays as a per-message
/// control before the reply of the request that made it, and this request's
/// own change (`current`) goes last.
fn plan_effort_controls<'a>(
    messages: &[JsonValue],
    records: &'a [EffortRecord],
    current: Option<&'a str>,
) -> EffortPlan<'a> {
    let top_level = match records.first() {
        Some((_, first)) => first.as_deref(),
        None => current,
    };
    let mut inserts: Vec<(usize, String)> = Vec::new();
    let mut tail = top_level;
    for (index, recorded) in records {
        if let Some(recorded) = recorded {
            record_effort(
                &mut tail,
                effort_insert_index(messages, *index),
                recorded,
                &mut inserts,
            );
        }
    }
    if let Some(current) = current {
        record_effort(
            &mut tail,
            effort_insert_index(messages, messages.len()),
            current,
            &mut inserts,
        );
    }
    EffortPlan {
        top_level,
        inserts,
        tail,
    }
}

/// The slot of an effort control for the
/// reply that lands at `end`: before the turn's user message, where
/// Anthropic applies it to that reply, or at `end` when the request
/// continues a tool loop, so it never lands between a `tool_use` and its
/// `tool_result`.
fn effort_insert_index(messages: &[JsonValue], end: usize) -> usize {
    (0..end)
        .rev()
        .find_map(|index| {
            let message = &messages[index];
            match wire_tag(message, "role") {
                Some(Role::Assistant) => Some(end),
                Some(Role::User) if !is_tool_results(message) => Some(index),
                _ => None,
            }
        })
        .unwrap_or(end)
}

/// Whether a wire `user` message carries tool results only (the wire form
/// of `toolResult` messages).
fn is_tool_results(message: &JsonValue) -> bool {
    let Some(blocks) = message.get("content").and_then(JsonValue::as_array) else {
        return false;
    };
    !blocks.is_empty()
        && blocks
            .iter()
            .all(|block| wire_type(block) == Some(BlockType::ToolResult))
}

/// Whether an effort exceeds `high` (`xhigh` or `max`): the levels that
/// refuse `disabled` thinking and turn `between_tools` into a 400.
fn effort_above_high(effort: Option<&str>) -> bool {
    matches!(
        effort.and_then(ThinkingLevel::parse),
        Some(ThinkingLevel::Xhigh | ThinkingLevel::Max)
    )
}

/// Whether the history forbids `disabled` thinking: Anthropic rejects a
/// per-message effort control with thinking off, and `disabled` above
/// `high` effort; both outlive a thinking toggle.
fn effort_controls_block_disabled_thinking(
    messages: &[JsonValue],
    records: &[EffortRecord],
) -> bool {
    let plan = plan_effort_controls(messages, records, None);
    !plan.inserts.is_empty() || effort_above_high(plan.top_level)
}

/// The wire messages with the planned effort controls spliced in.
fn insert_effort_controls(
    messages: Vec<JsonValue>,
    mut inserts: Vec<(usize, String)>,
) -> Vec<JsonValue> {
    if inserts.is_empty() {
        return messages;
    }
    inserts.sort_by_key(|(index, _)| *index);
    let control = |effort: String| json!({ "role": "system", "content": [], "output_config": { "effort": effort } });
    let mut wire = Vec::with_capacity(messages.len() + inserts.len());
    let mut pending = inserts.into_iter().peekable();
    for (index, message) in messages.into_iter().enumerate() {
        while let Some((_, effort)) = pending.next_if(|(at, _)| *at == index) {
            wire.push(control(effort));
        }
        wire.push(message);
    }
    wire.extend(pending.map(|(_, effort)| control(effort)));
    wire
}

/// For a per-message-effort model: the request's own
/// `thinking` (before the prefix binding) and the effort it asks for.
fn per_message_effort_thinking(
    options: &AnthropicOptions,
    disabled_thinking: Option<AnthropicDisabledThinking>,
    display: &str,
    messages: &[JsonValue],
    records: &[EffortRecord],
) -> (Option<JsonValue>, Option<String>) {
    match (options.thinking_enabled, disabled_thinking) {
        (None, _) => (None, None),
        (Some(true), _) => (
            Some(json!({ "type": "adaptive", "display": display })),
            requested_effort(options).map(str::to_owned),
        ),
        (Some(false), Some(AnthropicDisabledThinking::BetweenTools)) => {
            (Some(json!({ "type": "between_tools" })), None)
        }
        (Some(false), Some(AnthropicDisabledThinking::Disabled))
            if !effort_controls_block_disabled_thinking(messages, records) =>
        {
            (Some(json!({ "type": "disabled" })), None)
        }
        // Adaptive-only models cannot turn thinking off: an omitted
        // `thinking` is adaptive, so off pins the lowest effort.
        (Some(false), _) => (None, Some("low".to_owned())),
    }
}

/// Keywords Anthropic strict tool use rejects for the whole request.
const ANTHROPIC_STRICT_UNSUPPORTED_KEYWORDS: [&str; 11] = [
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "multipleOf",
    "maxItems",
    "uniqueItems",
    "minContains",
    "maxContains",
    "minProperties",
    "maxProperties",
];
const ANTHROPIC_STRICT_STRING_FORMATS: [&str; 10] = [
    "date-time",
    "time",
    "date",
    "duration",
    "email",
    "hostname",
    "uri",
    "ipv4",
    "ipv6",
    "uuid",
];

/// The models Anthropic accepts in `fallbacks`; `None` when the model
/// declares none.
fn allowed_fallbacks(
    model: &Model,
) -> Option<&[eukhe_types::pi_ai::AnthropicAllowedFallbackModel]> {
    model_compat(model)?
        .allowed_fallback_models
        .as_deref()
        .filter(|models| !models.is_empty())
}

/// TS `isAnthropicStrictUnsupportedKeyword`.
fn is_anthropic_strict_unsupported_keyword(key: &str, value: &JsonValue) -> bool {
    if ANTHROPIC_STRICT_UNSUPPORTED_KEYWORDS.contains(&key) {
        return true;
    }
    if key == "minItems" {
        // TS `value !== 0 && value !== 1`: exact comparison with the literals.
        #[allow(clippy::float_cmp)]
        let allowed = value.as_f64().is_some_and(|n| n == 0.0 || n == 1.0);
        return !allowed;
    }
    if key == "format" {
        return !value
            .as_str()
            .is_some_and(|format| ANTHROPIC_STRICT_STRING_FORMATS.contains(&format));
    }
    false
}

/// A tool's schema field: absent or `null` reads as `empty`.
fn schema_field(parameters: &JsonValue, key: &str, empty: JsonValue) -> JsonValue {
    match parameters.get(key) {
        None | Some(JsonValue::Null) => empty,
        Some(value) => value.clone(),
    }
}

/// TS `convertTools`.
pub(crate) fn convert_tools(
    tools: &[Tool],
    is_oauth_token: bool,
    supports_eager_tool_input_streaming: bool,
    strict_plan: &StrictPlan,
    cache_control: Option<&JsonValue>,
) -> Result<Vec<JsonValue>, Thrown> {
    let last = tools.len().saturating_sub(1);
    tools
        .iter()
        .enumerate()
        .map(|(index, tool)| {
            // One answer per tool: whether its schema goes strict.
            let strict = strict_plan
                .resolve(tool, Some(&is_anthropic_strict_unsupported_keyword))?
                == Some(true);
            let parameters = get_json_schema_tool_parameters(
                tool,
                if strict {
                    StrictToolParameters::Strict
                } else {
                    StrictToolParameters::AsDeclared
                },
            )?;
            let properties = schema_field(&parameters, "properties", json!({}));
            let required = schema_field(&parameters, "required", json!([]));
            let input_schema = if strict {
                let mut schema = match &parameters {
                    JsonValue::Object(object) => object.clone(),
                    _ => JsonObject::new(),
                };
                schema.insert("type".into(), "object".into());
                schema.insert("properties".into(), properties);
                schema.insert("required".into(), required);
                JsonValue::Object(schema)
            } else {
                json!({ "type": "object", "properties": properties, "required": required })
            };
            let mut converted = JsonObject::new();
            converted.insert(
                "name".into(),
                wire_tool_name(&tool.name, is_oauth_token).into(),
            );
            converted.insert("description".into(), tool.description.clone().into());
            if supports_eager_tool_input_streaming {
                converted.insert("eager_input_streaming".into(), true.into());
            }
            if strict {
                converted.insert("strict".into(), true.into());
            }
            converted.insert("input_schema".into(), input_schema);
            if let Some(cache_control) = cache_control.filter(|_| index == last) {
                converted.insert("cache_control".into(), cache_control.clone());
            }
            Ok(JsonValue::Object(converted))
        })
        .collect()
}

/// TS `DEFERRED_TOOL_PLACEHOLDER`.
fn deferred_tool_placeholder() -> JsonValue {
    json!({
        "name": "__pi_deferred_placeholder__",
        "description": "Reserved placeholder. Never available. Never call this.",
        "input_schema": { "type": "object", "properties": {}, "required": [] },
        "defer_loading": true,
    })
}

/// TS `getBetaFeatures`.
fn get_beta_features(
    model: &Model,
    messages: &[Message],
    is_oauth_token: bool,
    native_tool_changes: bool,
    thinking_binding: bool,
    options: &AnthropicOptions,
) -> Vec<String> {
    // The configured beta header of the model and of the request; the
    // request's wins.
    let is_beta_header = |name: &str| name.to_lowercase() == ANTHROPIC_BETA_HEADER;
    let configured = model
        .headers
        .iter()
        .flatten()
        .filter(|(name, _)| is_beta_header(name))
        .map(|(_, value)| Some(value.clone()))
        .chain(
            options
                .stream
                .request
                .headers
                .iter()
                .flatten()
                .filter(|(name, _)| is_beta_header(name))
                .map(|(_, value)| value.clone()),
        )
        .last();
    let dedupe = |features: Vec<String>| -> Vec<String> {
        let mut seen = HashSet::new();
        features
            .into_iter()
            .filter(|feature| seen.insert(feature.clone()))
            .collect()
    };
    match configured {
        Some(None) => return Vec::new(),
        Some(Some(value)) => {
            return dedupe(
                value
                    .split(',')
                    .map(|feature| js_trim(feature).to_owned())
                    .filter(|feature| !feature.is_empty())
                    .collect(),
            );
        }
        None => {}
    }
    let mut features: Vec<String> = Vec::new();
    if is_oauth_token {
        features.push("claude-code-20250219".into());
        features.push("oauth-2025-04-20".into());
    }
    if !get_current_tools(messages).is_empty()
        && !get_anthropic_compat(model).supports_eager_tool_input_streaming
    {
        features.push(FINE_GRAINED_TOOL_STREAMING_BETA.into());
    }
    if model.reasoning
        && options.thinking_enabled == Some(true)
        && options.interleaved_thinking.unwrap_or(true)
        && !adaptive_thinking(model)
    {
        features.push(INTERLEAVED_THINKING_BETA.into());
    }
    if allowed_fallbacks(model).is_some() {
        features.push(SERVER_SIDE_FALLBACK_BETA.into());
    }
    if supports_mid_convo_effort(model) {
        features.push(MID_CONVERSATION_OUTPUT_CONFIG_BETA.into());
    }
    // The binding beta follows the body's `thinking.block_binding`.
    if thinking_binding {
        features.push(THINKING_BINDING_CONTROLS_BETA.into());
    }
    if native_tool_changes {
        features.push(INLINE_TOOLS_BETA.into());
    }
    dedupe(features)
}

/// TS `buildParams`; also returns what the reply of a per-message-effort
/// model records in `providerThinkingLevel` (the effort the request left in
/// force, or [`NO_EFFORT`]); `None` for other models. An OAuth token's
/// billing header carries `client_version`.
///
/// eukhe addition: marked user blocks spend cache-mark slots first; the
/// optional marks take the slots left, in this order
/// (`eukhe_bend::rules::cache_marks::grant`): the system prompt's shared
/// prefix (the whole prompt without a
/// [`StreamOptions::system_cache_breakpoint`](crate::types::StreamOptions)),
/// the last tool, and the end of the session's tail of the prompt.
#[allow(clippy::too_many_lines)] // 1:1 port of the TS `buildParams` body.
pub(crate) fn build_params(
    model: &Model,
    messages: &[Message],
    is_oauth_token: bool,
    client_version: &str,
    options: &AnthropicOptions,
) -> Result<(JsonObject, Option<String>), Thrown> {
    let cache_control = get_cache_control(
        model,
        options.stream.cache_retention,
        options.stream.request.env.as_ref(),
    );
    let compat = get_anthropic_compat(model);
    let model_compat = model_compat(model);
    let mid_convo_effort = supports_mid_convo_effort(model);
    let initial_system = get_initial_system_message(messages);
    // eukhe addition: the shared prefix of the prompt and the session's tail
    // go as blocks of their own, so the prefix's mark is the same in every
    // session.
    let (system_prefix, system_tail) = split_system_prompt(
        initial_system,
        options.stream.system_cache_breakpoint.as_deref(),
    );
    let normalize =
        |id: &str, _: &Model, _: &eukhe_types::pi_ai::AssistantMessage| normalize_tool_call_id(id);
    let transformed = transform_messages(messages, model, Some(&normalize));
    let conversation = if initial_system.is_some() {
        &transformed[1..]
    } else {
        &transformed[..]
    };
    let initial_tools: &[Tool] = initial_system
        .and_then(|system| system.tools_added.as_deref())
        .unwrap_or_default();
    let native_tool_changes = compat.supports_mid_convo_system_messages
        && compat.supports_mid_convo_tool_changes
        && !initial_tools.is_empty();
    let request_tools: Cow<'_, [Tool]> = if native_tool_changes {
        Cow::Borrowed(initial_tools)
    } else {
        Cow::Owned(get_current_tools(messages))
    };
    let added_tools = conversation
        .iter()
        .filter(|_| native_tool_changes)
        .filter_map(|message| match message {
            Message::System(system) => system.tools_added.as_ref(),
            Message::User(_) | Message::Assistant(_) | Message::ToolResult(_) => None,
        })
        .flatten();
    let strict = StrictPlan::new(
        request_tools.iter().chain(added_tools),
        StrictSupport {
            supported: compat.supports_strict_tools,
            cap: compat.strict_cap,
        },
        Some(&is_anthropic_strict_unsupported_keyword),
    )?;
    let converted = convert_messages(
        conversation,
        &ConvertSettings {
            is_oauth_token,
            cache_control: cache_control.as_ref(),
            allow_empty_signature: compat.allow_empty_signature,
            managed_provider: mid_convo_effort.then_some(model.provider.as_str()),
            native_tools: native_tool_changes.then_some(NativeTools {
                supports_eager_tool_input_streaming: compat.supports_eager_tool_input_streaming,
                strict: &strict,
            }),
        },
    )?;
    let display = options.thinking_display.as_deref().unwrap_or("summarized");
    // A per-message-effort model: the request's own
    // thinking and effort, the prefix binding, then the effort plan.
    let mut effort_thinking: Option<JsonValue> = None;
    let current_effort: Option<String>;
    let mut effort_plan: Option<EffortPlan> = None;
    let wire_messages = if mid_convo_effort {
        let records = &converted.assistant_levels;
        let (mut thinking, current) = per_message_effort_thinking(
            options,
            model_compat.and_then(|compat| compat.disabled_thinking),
            display,
            &converted.messages,
            records,
        );
        let binding = model_compat
            .and_then(|compat| compat.supports_thinking_binding_controls)
            .unwrap_or(true);
        if binding {
            let bound = thinking.get_or_insert_with(|| json!({ "type": "adaptive" }));
            if matches!(
                wire_type(bound),
                Some(ThinkingType::Adaptive | ThinkingType::Enabled)
            ) {
                bound["block_binding"] = json!({ "prefix_mismatch_behavior": "drop_block" });
            }
        }
        current_effort = current;
        let mut plan =
            plan_effort_controls(&converted.messages, records, current_effort.as_deref());
        // `between_tools` is a 400 at `xhigh`/`max` effort, and the effort in
        // force outlives a thinking toggle: the default adaptive request
        // accepts every effort.
        thinking = thinking.filter(|thinking| {
            wire_type(thinking) != Some(ThinkingType::BetweenTools)
                || !effort_above_high(plan.top_level)
        });
        let inserts = std::mem::take(&mut plan.inserts);
        effort_thinking = thinking;
        effort_plan = Some(plan);
        insert_effort_controls(converted.messages, inserts)
    } else {
        converted.messages
    };
    let betas = get_beta_features(
        model,
        messages,
        is_oauth_token,
        native_tool_changes,
        effort_thinking
            .as_ref()
            .is_some_and(|thinking| thinking.get("block_binding").is_some()),
        options,
    );

    let tool_cache_control = cache_control
        .as_ref()
        .filter(|_| compat.supports_cache_control_on_tools);
    let [prefix_mark, tools_mark, tail_mark] = eukhe_bend::rules::cache_marks::grant(
        placed_marks(&wire_messages, "cache_control"),
        [
            cache_control.is_some() && !system_prefix.is_empty(),
            tool_cache_control.is_some() && !request_tools.is_empty(),
            cache_control.is_some() && !system_tail.is_empty(),
        ],
    );

    let mut params = JsonObject::new();
    params.insert("model".into(), model.id.as_ref().into());
    params.insert("messages".into(), JsonValue::Array(wire_messages));
    params.insert(
        "max_tokens".into(),
        options.stream.max_tokens.unwrap_or(model.max_tokens).into(),
    );
    params.insert("stream".into(), true.into());
    if !betas.is_empty() {
        params.insert("betas".into(), betas.into());
    }

    let system_block = |text: &str, marked: bool| {
        let mut block = json!({ "type": "text", "text": text });
        mark_cache_control(&mut block, cache_control.as_ref(), marked);
        block
    };
    let mut system = Vec::new();
    if is_oauth_token {
        // Claude Code's billing attribution opens `system`, uncached; the
        // client patches its `cch` into the serialized body. The identity
        // block after it is too short to be worth a mark.
        let first_user_text = params
            .get("messages")
            .and_then(JsonValue::as_array)
            .map_or("", |messages| billing::first_user_text(messages));
        system.push(json!({
            "type": "text",
            "text": billing::billing_header(first_user_text, client_version),
        }));
        system.push(json!({ "type": "text", "text": CLAUDE_CODE_SYSTEM_PROMPT }));
    }
    for (text, marked) in [(&system_prefix, prefix_mark), (&system_tail, tail_mark)] {
        if !text.is_empty() {
            system.push(system_block(&sanitize_surrogates(text), marked));
        }
    }
    if !system.is_empty() {
        params.insert("system".into(), JsonValue::Array(system));
    }

    if let Some(temperature) = options.stream.temperature.filter(|_| {
        options.thinking_enabled != Some(true) && !mid_convo_effort && compat.supports_temperature
    }) {
        params.insert(
            "temperature".into(),
            crate::utils::js::js_number_value(temperature),
        );
    }

    let tools_cache = tool_cache_control.filter(|_| tools_mark);
    if native_tool_changes {
        let mut tools = convert_tools(
            initial_tools,
            is_oauth_token,
            compat.supports_eager_tool_input_streaming,
            &strict,
            tools_cache,
        )?;
        tools.push(deferred_tool_placeholder());
        params.insert("tools".into(), JsonValue::Array(tools));
    } else if !request_tools.is_empty() {
        params.insert(
            "tools".into(),
            JsonValue::Array(convert_tools(
                &request_tools,
                is_oauth_token,
                compat.supports_eager_tool_input_streaming,
                &strict,
                tools_cache,
            )?),
        );
    }

    let recorded_effort = effort_plan.map(|plan| {
        if let Some(thinking) = effort_thinking {
            params.insert("thinking".into(), thinking);
        }
        if let Some(effort) = plan.top_level {
            params.insert("output_config".into(), json!({ "effort": effort }));
        }
        plan.tail.unwrap_or(NO_EFFORT).to_owned()
    });
    if !mid_convo_effort && model.reasoning {
        let quirks = Quirks::of(model);
        if options.thinking_enabled == Some(true) {
            let adaptive = adaptive_thinking(model);
            // `display` only where the model takes it (Claude 4.7 and later;
            // 4.6 rejects it with a 400).
            let thinking = if adaptive {
                let mut thinking = json!({ "type": "adaptive" });
                if quirks.thinking_display() == Some(true) {
                    thinking["display"] = display.into();
                }
                thinking
            } else {
                // No budget from the caller: the default budget of the
                // smallest level.
                let budget = options
                    .thinking_budget_tokens
                    .filter(|&b| b != 0)
                    .unwrap_or_else(|| thinking_budget_for_level(ThinkingLevel::Minimal, None));
                json!({ "type": "enabled", "budget_tokens": budget, "display": display })
            };
            params.insert("thinking".into(), thinking);
            // The level rides along as the effort where the model's thinking
            // control takes one: the adaptive tag alone (MiniMax), or a
            // budget model with `budget_effort` (Opus 4.5).
            let effort = options.effort.as_ref().filter(|effort| {
                !effort.is_empty()
                    && if adaptive {
                        *effort != ADAPTIVE_TAG_EFFORT
                    } else {
                        quirks.budget_effort() == Some(true)
                    }
            });
            if let Some(effort) = effort {
                params.insert("output_config".into(), json!({ "effort": effort }));
            }
        } else if options.thinking_enabled == Some(false) {
            if quirks.between_tools_thinking() == Some(true) {
                // Sonnet 5.5 rejects `disabled`; `between_tools` is
                // its lowest setting and pins no effort.
                params.insert("thinking".into(), json!({ "type": "between_tools" }));
            } else if adaptive_only_thinking(model) && quirks.disabled_thinking() != Some(true) {
                // An adaptive-only model rejects `disabled`; an
                // omitted `thinking` is adaptive, so the lowest effort is
                // pinned.
                params.insert("output_config".into(), json!({ "effort": "low" }));
            } else if thinking_level_map(model).and_then(|map| map.get(&ModelThinkingLevel::Off))
                != Some(&None)
            {
                params.insert("thinking".into(), json!({ "type": "disabled" }));
            }
        }
    }

    if let Some(JsonValue::String(user_id)) = options
        .stream
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("user_id"))
    {
        params.insert("metadata".into(), json!({ "user_id": user_id }));
    }

    if let Some(tool_choice) = &options.tool_choice {
        params.insert(
            "tool_choice".into(),
            match tool_choice {
                AnthropicToolChoice::Auto => json!({ "type": "auto" }),
                AnthropicToolChoice::Any => json!({ "type": "any" }),
                AnthropicToolChoice::None => json!({ "type": "none" }),
                AnthropicToolChoice::Tool { name } => json!({ "type": "tool", "name": name }),
            },
        );
    }

    if let Some(models) = allowed_fallbacks(model) {
        params.insert(
            "fallbacks".into(),
            JsonValue::Array(
                models
                    .iter()
                    .map(|fallback| json!({ "model": fallback.model }))
                    .collect(),
            ),
        );
    }

    Ok((params, recorded_effort))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eukhe_types::pi_ai::TextContent;

    fn tool_result(is_error: bool) -> ToolResultMessage {
        ToolResultMessage {
            tool_call_id: "c1".to_string(),
            tool_name: "shot".to_string(),
            content: vec![
                UserContentBlock::Text(TextContent::new("failed")),
                UserContentBlock::Image(eukhe_types::pi_ai::ImageContent {
                    data: "AA==".to_string(),
                    mime_type: "image/png".to_string(),
                }),
            ],
            details: None,
            usage: None,
            nested_calls: None,
            is_error,
            timestamp: 1,
            duration_ms: None,
        }
    }

    /// Regression: an error tool result that carried an image was sent
    /// with the image block, which Anthropic refuses ("all content must be
    /// type `text` if `is_error` is true"); every later request of the
    /// session failed the same way. Its images now go as text lines; a
    /// successful result keeps them.
    #[test]
    fn an_error_tool_result_sends_text_only() {
        assert_eq!(
            (
                convert_tool_result(&tool_result(true)),
                convert_tool_result(&tool_result(false)),
            ),
            (
                json!({
                    "type": "tool_result",
                    "tool_use_id": "c1",
                    "content": "failed\n[image omitted: error result]",
                    "is_error": true,
                }),
                json!({
                    "type": "tool_result",
                    "tool_use_id": "c1",
                    "content": [
                        { "type": "text", "text": "failed" },
                        {
                            "type": "image",
                            "source": { "type": "base64", "media_type": "image/png", "data": "AA==" },
                        },
                    ],
                    "is_error": false,
                }),
            )
        );
    }

    #[test]
    fn normalizes_tool_call_ids() {
        assert_eq!(normalize_tool_call_id("call|abc.def"), "call_abc_def");
        assert_eq!(normalize_tool_call_id(&"a".repeat(70)), "a".repeat(64));
        assert_eq!(normalize_tool_call_id("x😀"), "x__");
    }

    #[test]
    fn claude_code_names() {
        assert_eq!(to_claude_code_name("todowrite"), "TodoWrite");
        assert_eq!(to_claude_code_name("custom"), "custom");
    }
}
