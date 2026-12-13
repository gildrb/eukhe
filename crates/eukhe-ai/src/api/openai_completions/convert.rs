//! Transcript → Chat Completions `messages` and `tools` (TS `convertMessages`,
//! `convertTools`), plus the `reasoning_details` replay helpers.

use crate::types::IndexMap;
use eukhe_bend::rules::model_facts;
use serde_json::json;

use super::compat::ResolvedCompat;
use super::tags::ReasoningDetailType;
use crate::api::constrained_sampling::{
    get_grammar_tool_input, get_json_schema_tool_parameters, resolve_grammar_constrained_sampling,
    ConstrainedSamplingError, StrictPlan, StrictSupport, StrictToolParameters,
};
use crate::api::transform_messages::transform_messages;
use crate::quirks::Quirks;
use crate::types::{
    AssistantContentBlock, AssistantMessage, JsonObject, JsonValue, Message, Modality, Model,
    TextContent, Tool, TranscriptContext, UserContent, UserContentBlock,
};
use crate::utils::diagnostics::Thrown;
use crate::utils::hash::short_hash;
use crate::utils::js::{js_trim, js_truthy, json_stringify, utf16_len, utf16_prefix};
use crate::utils::sanitize_unicode::sanitize_surrogates;
use crate::utils::text::{
    join_with, render_system_message_update, split_system_prompt, MessageContent,
};
use crate::utils::transcript::{resolve_transcript, resolve_transcript_tools, TranscriptTools};
use crate::utils::wire_type::{parse_tag, wire_type};

/// TS `ConvertCompletionsMessagesOptions`.
#[derive(Debug, Clone, Default)]
pub struct ConvertCompletionsMessagesOptions<'a> {
    /// Tool name → grammar input property of tools sent as `OpenAI` custom tools.
    pub grammar_tool_input_properties: Option<&'a IndexMap<String, String>>,
    /// eukhe addition: the Anthropic-format `cache_control` mark of this
    /// request. When set, user and assistant text blocks carrying a
    /// `cache_breakpoint` get it as an explicit prompt-cache breakpoint; an
    /// assistant message with a marked block sends its text as text parts.
    pub cache_control: Option<&'a JsonValue>,
    /// eukhe addition: [`crate::types::StreamOptions::system_cache_breakpoint`].
    /// With `cache_control` set, a split leading prompt goes as two text
    /// parts, its shared prefix and the session's tail, each marked
    /// separately.
    pub system_cache_breakpoint: Option<&'a str>,
}

/// Both directions use the same fields, in streamed delta priority order.
pub(super) const REASONING_FIELDS: [&str; 3] = ["reasoning_content", "reasoning", "reasoning_text"];

/// Some hosts sign `reasoning` as `reasoning_content` and expect that name on replay.
pub(super) fn reasoning_signature<'a>(model: &Model, field: &'a str) -> &'a str {
    if field == "reasoning"
        && model_facts::flag(Quirks::of(model).reasoning_content_signature(), false)
    {
        "reasoning_content"
    } else {
        field
    }
}

fn has_valid_common_reasoning_detail_fields(candidate: &JsonObject) -> bool {
    matches!(
        candidate.get("id"),
        None | Some(JsonValue::Null | JsonValue::String(_))
    ) && matches!(candidate.get("format"), None | Some(JsonValue::String(_)))
        && matches!(candidate.get("index"), None | Some(JsonValue::Number(_)))
}

/// TS `isOpenAIReasoningDetail`.
pub(crate) fn is_openai_reasoning_detail(detail: &JsonValue) -> bool {
    let Some(detail) = detail.as_object() else {
        return false;
    };
    if !has_valid_common_reasoning_detail_fields(detail) {
        return false;
    }
    match object_type(detail) {
        Some(ReasoningDetailType::Summary) => {
            detail.get("summary").is_some_and(JsonValue::is_string)
        }
        Some(ReasoningDetailType::Encrypted) => {
            detail.get("data").is_some_and(JsonValue::is_string)
        }
        Some(ReasoningDetailType::Text) => {
            detail.get("text").is_some_and(JsonValue::is_string)
                && matches!(
                    detail.get("signature"),
                    None | Some(JsonValue::Null | JsonValue::String(_))
                )
        }
        None => false,
    }
}

fn parse_openai_reasoning_details(signature: Option<&str>) -> Option<Vec<JsonValue>> {
    match serde_json::from_str(signature?).ok()? {
        JsonValue::Array(details)
            if !details.is_empty() && details.iter().all(is_openai_reasoning_detail) =>
        {
            Some(details)
        }
        _ => None,
    }
}

fn parse_legacy_encrypted_reasoning_detail(signature: Option<&str>) -> Option<JsonValue> {
    let parsed: JsonValue = serde_json::from_str(signature?).ok()?;
    let valid = wire_type(&parsed) == Some(ReasoningDetailType::Encrypted)
        && ["id", "data"].iter().all(|key| {
            parsed
                .get(*key)
                .and_then(JsonValue::as_str)
                .is_some_and(|text| !text.is_empty())
        })
        && is_openai_reasoning_detail(&parsed);
    valid.then_some(parsed)
}

/// Assign `key` from `source` the way TS assigns a possibly-`undefined`
/// property: an absent source value leaves the key `undefined`, which
/// `JSON.stringify` omits, so it is removed.
fn assign_from(target: &mut JsonObject, source: &JsonObject, key: &str) {
    match source.get(key) {
        Some(value) => {
            target.insert(key.to_owned(), value.clone());
        }
        None => {
            target.shift_remove(key);
        }
    }
}

fn fill_missing_common_reasoning_detail_fields(target: &mut JsonObject, source: &JsonObject) {
    if matches!(target.get("id"), None | Some(JsonValue::Null)) {
        assign_from(target, source, "id");
    }
    if !target.get("format").is_some_and(js_truthy) {
        assign_from(target, source, "format");
    }
    if matches!(target.get("index"), None | Some(JsonValue::Null)) {
        assign_from(target, source, "index");
    }
}

fn append_text_field(target: &mut JsonObject, source: &JsonObject, key: &str) {
    let appended = source
        .get(key)
        .and_then(JsonValue::as_str)
        .unwrap_or_default();
    if let Some(JsonValue::String(text)) = target.get_mut(key) {
        text.push_str(appended);
    }
}

/// TS `appendOpenAIReasoningDetail`: consecutive text/summary deltas merge
/// into one logical entry; encrypted entries stay discrete. `detail` must
/// satisfy [`is_openai_reasoning_detail`].
pub(crate) fn append_openai_reasoning_detail(details: &mut Vec<JsonValue>, detail: &JsonValue) {
    let Some(source) = detail.as_object() else {
        return;
    };
    let detail_type = object_type(source);
    if let Some(last) = details.last_mut().and_then(JsonValue::as_object_mut) {
        let last_type = object_type(last);
        if detail_type == Some(ReasoningDetailType::Text)
            && last_type == Some(ReasoningDetailType::Text)
        {
            append_text_field(last, source, "text");
            if !last.get("signature").is_some_and(js_truthy) {
                assign_from(last, source, "signature");
            }
            fill_missing_common_reasoning_detail_fields(last, source);
            return;
        }
        if detail_type == Some(ReasoningDetailType::Summary)
            && last_type == Some(ReasoningDetailType::Summary)
        {
            append_text_field(last, source, "summary");
            fill_missing_common_reasoning_detail_fields(last, source);
            return;
        }
    }
    details.push(detail.clone());
}

/// A reasoning detail object's `type`.
fn object_type(object: &JsonObject) -> Option<ReasoningDetailType> {
    object
        .get("type")
        .and_then(JsonValue::as_str)
        .and_then(parse_tag)
}

/// TS `normalizeToolCallId` inside `convertMessages`.
fn normalize_tool_call_id(model: &Model, id: &str) -> String {
    // JS `replace(/[^a-zA-Z0-9_-]/g, "_")` works on UTF-16 code units.
    fn sanitize(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                out.push(c);
            } else {
                for _ in 0..c.len_utf16() {
                    out.push('_');
                }
            }
        }
        out
    }
    if let Some((call, item)) = id.split_once('|') {
        let mut combined_id = sanitize(call);
        let call_len = combined_id.len();
        if !item.is_empty() {
            combined_id.push('_');
            combined_id.push_str(&sanitize(item));
        }
        if combined_id.len() <= 40 {
            return combined_id;
        }
        let hash: String = short_hash(id).chars().take(8).collect();
        // Sanitized ids are ASCII; the prefix comes from the call alone.
        combined_id.truncate(call_len.min(40 - hash.len() - 1));
        combined_id.push('_');
        combined_id.push_str(&hash);
        return combined_id;
    }
    // The host's longest tool-call id (rulebook `tool_call_id_limit`).
    if let Some(limit) = Quirks::of(model)
        .tool_call_id_limit()
        .and_then(|limit| usize::try_from(limit).ok())
        .filter(|limit| utf16_len(id) > *limit)
    {
        return utf16_prefix(id, limit).to_owned();
    }
    id.to_owned()
}

fn image_url(mime_type: &str, data: &str) -> JsonValue {
    json!({
        "type": "image_url",
        "image_url": { "url": format!("data:{mime_type};base64,{data}") },
    })
}

fn text_part(text: &TextContent, cache_control: Option<&JsonValue>) -> JsonValue {
    let mut part = json!({ "type": "text", "text": sanitize_surrogates(&text.text) });
    if let Some(mark) = cache_control.filter(|_| text.cache_breakpoint.is_some()) {
        part["cache_control"] = mark.clone();
    }
    part
}

/// The same strict budget covers top-level and mid-conversation tools.
pub(super) struct ConvertedTranscript {
    pub messages: Vec<JsonValue>,
    pub request_tools: Vec<Tool>,
    pub strict_plan: StrictPlan,
}

/// TS `convertMessages`.
///
/// # Errors
///
/// Fails when a grammar tool call cannot be replayed (non-string input) or
/// a tool added mid-conversation has an invalid constrained-sampling config.
pub(crate) fn convert_messages(
    model: &Model,
    context: &TranscriptContext,
    compat: &ResolvedCompat,
    options: &ConvertCompletionsMessagesOptions<'_>,
) -> Result<Vec<JsonValue>, Thrown> {
    let normalized_context =
        resolve_transcript(context.clone(), compat.supports_mid_convo_system_messages);
    Ok(convert_transcript(model, &normalized_context, compat, options)?.messages)
}

/// The stream has already resolved system updates before setting up grammar tools.
#[allow(clippy::too_many_lines)] // One ordered pass over transcript roles.
pub(super) fn convert_transcript(
    model: &Model,
    normalized_context: &TranscriptContext,
    compat: &ResolvedCompat,
    options: &ConvertCompletionsMessagesOptions<'_>,
) -> Result<ConvertedTranscript, Thrown> {
    let mut params: Vec<JsonValue> = Vec::new();

    let normalize = |id: &str, _: &Model, _: &AssistantMessage| normalize_tool_call_id(model, id);
    let transformed_messages =
        transform_messages(normalized_context.messages(), model, Some(&normalize));
    let transcript_tools = resolve_transcript_tools(
        normalized_context.messages(),
        compat.supports_mid_convo_system_messages == Some(true)
            && compat.supports_mid_convo_tool_additions == Some(true),
    );
    let strict_plan =
        request_strict_plan(normalized_context.messages(), &transcript_tools, compat)?;
    let instruction_role = if model.reasoning && compat.supports_developer_role {
        "developer"
    } else {
        "system"
    };

    let bridge = || {
        json!({
            "role": "assistant",
            "content": "I have processed the tool results.",
        })
    };
    let mut previous: Option<&Message> = None;
    let mut image_blocks = Vec::new();
    for (i, msg) in transformed_messages.iter().enumerate() {
        // Some providers don't allow user messages directly after tool results.
        if compat.requires_assistant_after_tool_result
            && matches!(previous, Some(Message::ToolResult(_)))
            && matches!(msg, Message::User(_))
        {
            params.push(bridge());
        }

        match msg {
            Message::System(system) => {
                let added_tools: &[Tool] = if i > 0 && transcript_tools.anchors_additions {
                    system.tools_added.as_deref().unwrap_or_default()
                } else {
                    &[]
                };
                if !added_tools.is_empty() {
                    params.push(json!({
                        "role": "system",
                        "tools": convert_tools(added_tools, compat, &strict_plan)?,
                    }));
                }
                // eukhe addition: with cache marks, a split leading prompt
                // sends its shared prefix as a text part of its own.
                let (text, tail) = if i == 0 {
                    split_system_prompt(
                        Some(system),
                        options.cache_control.and(options.system_cache_breakpoint),
                    )
                } else {
                    (render_system_message_update(system), String::new())
                };
                let instruction = match (text.is_empty(), tail.is_empty()) {
                    (true, true) => None,
                    (false, true) => Some(json!(sanitize_surrogates(&text))),
                    (true, false) => Some(json!(sanitize_surrogates(&tail))),
                    (false, false) => Some(json!([
                        { "type": "text", "text": sanitize_surrogates(&text) },
                        { "type": "text", "text": sanitize_surrogates(&tail) },
                    ])),
                };
                if let Some(content) = instruction {
                    params.push(json!({ "role": instruction_role, "content": content }));
                }
            }
            Message::User(user) => match &user.content {
                UserContent::Text(text) => {
                    params.push(json!({ "role": "user", "content": sanitize_surrogates(text) }));
                }
                UserContent::Blocks(blocks) => {
                    let parts: Vec<JsonValue> = blocks
                        .iter()
                        .filter_map(|item| match item {
                            UserContentBlock::Text(text) => (!text.text.is_empty())
                                .then(|| text_part(text, options.cache_control)),
                            UserContentBlock::Image(image) => {
                                Some(image_url(&image.mime_type, &image.data))
                            }
                        })
                        .collect();
                    if parts.is_empty() {
                        continue;
                    }
                    params.push(json!({ "role": "user", "content": parts }));
                }
            },
            Message::Assistant(assistant) => {
                let Some(message) = convert_assistant(model, compat, options, assistant)? else {
                    continue;
                };
                params.push(message);
            }
            Message::ToolResult(tool_msg) => {
                let text_result = tool_msg.content.content_text("\n");
                let has_images = tool_msg
                    .content
                    .iter()
                    .any(|block| matches!(block, UserContentBlock::Image(_)));
                let tool_result_text = if !text_result.is_empty() {
                    text_result.as_ref()
                } else if has_images {
                    "(see attached image)"
                } else {
                    "(no tool output)"
                };
                let mut tool_result_msg = json!({
                    "role": "tool",
                    "content": sanitize_surrogates(tool_result_text),
                    "tool_call_id": tool_msg.tool_call_id,
                });
                if compat.requires_tool_result_name && !tool_msg.tool_name.is_empty() {
                    tool_result_msg["name"] = json!(tool_msg.tool_name);
                }
                params.push(tool_result_msg);

                if has_images && model.input.contains(&Modality::Image) {
                    for block in &tool_msg.content {
                        if let UserContentBlock::Image(image) = block {
                            image_blocks.push(image_url(&image.mime_type, &image.data));
                        }
                    }
                }

                // Batch a run's images after the last result, before the next role.
                if !image_blocks.is_empty()
                    && !matches!(
                        transformed_messages.get(i + 1),
                        Some(Message::ToolResult(_))
                    )
                {
                    if compat.requires_assistant_after_tool_result {
                        params.push(bridge());
                    }
                    let mut parts = vec![json!({
                        "type": "text",
                        "text": "Attached image(s) from tool result:",
                    })];
                    parts.append(&mut image_blocks);
                    params.push(json!({ "role": "user", "content": parts }));
                    previous = None;
                    continue;
                }
            }
        }

        previous = Some(msg);
    }

    Ok(ConvertedTranscript {
        messages: params,
        request_tools: transcript_tools.request_tools,
        strict_plan,
    })
}

/// The assistant branch of `convertMessages`; `None` when the message has no
/// content and no tool calls and is skipped.
// One branch of the TS loop, kept in TS statement order.
#[allow(clippy::too_many_lines)]
fn convert_assistant(
    model: &Model,
    compat: &ResolvedCompat,
    options: &ConvertCompletionsMessagesOptions<'_>,
    msg: &AssistantMessage,
) -> Result<Option<JsonValue>, Thrown> {
    let mut texts = Vec::new();
    let mut thinking = Vec::new();
    let mut tool_calls = Vec::new();
    let mut signed_details = None;
    for block in &msg.content {
        match block {
            AssistantContentBlock::Text(text) => {
                if !js_trim(&text.text).is_empty() {
                    texts.push(text);
                }
            }
            AssistantContentBlock::Thinking(block) => {
                // An empty thinking block can still carry signed replay data.
                signed_details = signed_details.or_else(|| {
                    parse_openai_reasoning_details(block.thinking_signature.as_deref())
                });
                if !js_trim(&block.thinking).is_empty() {
                    thinking.push(block);
                }
            }
            AssistantContentBlock::ToolCall(call) => tool_calls.push(call),
        }
    }

    let thinking_as_text = compat.requires_thinking_as_text && !thinking.is_empty();
    if texts.is_empty() && !thinking_as_text && tool_calls.is_empty() {
        return Ok(None);
    }
    let preserved_reasoning_details = signed_details.or_else(|| {
        let legacy: Vec<_> = tool_calls
            .iter()
            .filter_map(|call| {
                parse_legacy_encrypted_reasoning_detail(call.thought_signature.as_deref())
            })
            .collect();
        (!legacy.is_empty()).then_some(legacy)
    });

    // A replayed answer stays a string unless thinking or a cache mark needs parts.
    let marked =
        options.cache_control.is_some() && texts.iter().any(|text| text.cache_breakpoint.is_some());
    let content = if thinking_as_text || marked {
        let mut parts = Vec::with_capacity(texts.len() + usize::from(thinking_as_text));
        if thinking_as_text {
            let joined = join_with(
                "\n\n",
                thinking
                    .iter()
                    .map(|block| sanitize_surrogates(&block.thinking)),
            );
            parts.push(json!({ "type": "text", "text": joined }));
        }
        parts.extend(
            texts
                .iter()
                .map(|text| text_part(text, options.cache_control)),
        );
        JsonValue::Array(parts)
    } else if !texts.is_empty() || compat.requires_assistant_after_tool_result {
        JsonValue::String(texts.iter().map(|text| text.text.as_ref()).collect())
    } else {
        JsonValue::Null
    };
    let mut assistant_msg = JsonObject::new();
    assistant_msg.insert("role".into(), json!("assistant"));
    assistant_msg.insert("content".into(), content);

    // Structured replay data replaces the raw reasoning field.
    if let Some(field) = thinking
        .first()
        .filter(|_| !thinking_as_text && preserved_reasoning_details.is_none())
        .and_then(|block| block.thinking_signature.as_deref())
        .filter(|field| REASONING_FIELDS.contains(field))
    {
        let joined = join_with("\n", thinking.iter().map(|block| &block.thinking));
        assistant_msg.insert(
            reasoning_signature(model, field).into(),
            JsonValue::String(joined),
        );
    }

    if !tool_calls.is_empty() {
        let mut converted = Vec::with_capacity(tool_calls.len());
        for tool_call in &tool_calls {
            let custom_input_property = options
                .grammar_tool_input_properties
                .and_then(|properties| properties.get(&tool_call.name));
            converted.push(match custom_input_property {
                Some(property) => {
                    let input =
                        get_grammar_tool_input(&tool_call.name, &tool_call.arguments, property)?;
                    json!({
                        "id": tool_call.id,
                        "type": "custom",
                        "custom": {
                            "name": tool_call.name,
                            "input": sanitize_surrogates(input),
                        },
                    })
                }
                None => json!({
                    "id": tool_call.id,
                    "type": "function",
                    "function": {
                        "name": tool_call.name,
                        "arguments": json_stringify(&JsonValue::Object(tool_call.arguments.clone())),
                    },
                }),
            });
        }
        assistant_msg.insert("tool_calls".into(), JsonValue::Array(converted));
    }
    if let Some(details) = preserved_reasoning_details {
        assistant_msg.insert("reasoning_details".into(), JsonValue::Array(details));
    }
    if compat.requires_reasoning_content_on_assistant_messages
        && model.reasoning
        && !assistant_msg.contains_key("reasoning_content")
    {
        assistant_msg.insert("reasoning_content".into(), json!(""));
    }
    Ok(Some(JsonValue::Object(assistant_msg)))
}

/// The strict schema plan of one request: its top-level tools and, when
/// the transcript anchors additions, every tool a later system message
/// adds.
///
/// # Errors
///
/// Fails on strict-mode constrained-sampling configs the provider cannot
/// take.
pub(crate) fn request_strict_plan(
    messages: &[Message],
    transcript_tools: &TranscriptTools,
    compat: &ResolvedCompat,
) -> Result<StrictPlan, ConstrainedSamplingError> {
    let added = messages
        .iter()
        .skip(1)
        .filter(|_| transcript_tools.anchors_additions)
        .filter_map(|message| match message {
            Message::System(system) => system.tools_added.as_ref(),
            Message::User(_) | Message::Assistant(_) | Message::ToolResult(_) => None,
        })
        .flatten();
    StrictPlan::new(
        transcript_tools.request_tools.iter().chain(added),
        StrictSupport {
            supported: compat.supports_strict_mode,
            cap: compat.strict_cap,
        },
        None,
    )
}

/// TS `convertTools`.
///
/// # Errors
///
/// Fails on invalid grammar or strict-mode constrained-sampling configs.
pub(crate) fn convert_tools(
    tools: &[Tool],
    compat: &ResolvedCompat,
    strict_plan: &StrictPlan,
) -> Result<Vec<JsonValue>, Thrown> {
    tools
        .iter()
        .map(|tool| {
            if let Some(grammar) =
                resolve_grammar_constrained_sampling(tool, compat.supports_openai_grammar_tools)?
            {
                return Ok(json!({
                    "type": "custom",
                    "custom": {
                        "name": tool.name,
                        "description": tool.description,
                        "format": {
                            "type": "grammar",
                            "grammar": {
                                "syntax": grammar.format,
                                "definition": grammar.definition,
                            },
                        },
                    },
                }));
            }
            let strict = strict_plan.resolve(tool, None)?;
            let mut function = json!({
                "name": tool.name,
                "description": tool.description,
                "parameters": get_json_schema_tool_parameters(
                    tool,
                    if strict == Some(true) {
                        StrictToolParameters::Strict
                    } else {
                        StrictToolParameters::AsDeclared
                    },
                )?,
            });
            // Only include strict if provider supports it. Some reject unknown fields.
            if compat.supports_strict_mode {
                function["strict"] = json!(strict.unwrap_or(false));
            }
            Ok(json!({ "type": "function", "function": function }))
        })
        .collect()
}
