//! `convertMessages` of `google-shared.ts`: transcript messages to Gemini
//! `Content[]`.

use crate::utils::text::MessageContent;
use eukhe_types::pi_ai::{
    AssistantContentBlock, AssistantMessage, JsonObject, JsonValue, Message, Model,
    ToolResultMessage, TranscriptContext, UserContent, UserContentBlock, UserMessage,
};
use serde_json::json;

use super::super::transform_messages::transform_messages;
use super::{
    is_valid_thought_signature, requires_tool_call_id, supports_multimodal_function_response,
};
use crate::utils::js::js_trim;
use crate::utils::sanitize_unicode::sanitize_surrogates;
use crate::utils::transcript::{collapse_system_messages, without_initial_system_message};

/// `id.replace(/[^a-zA-Z0-9_-]/g, "_").slice(0, 64)`: the regex has no `u`
/// flag, so every UTF-16 code unit of a non-matching char becomes `_`.
fn sanitize_tool_call_id(id: &str) -> String {
    id.encode_utf16()
        .take(64)
        .map(|unit| {
            char::from_u32(u32::from(unit))
                .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
                .unwrap_or('_')
        })
        .collect()
}

fn inline_data_part(mime_type: &str, data: &str) -> JsonValue {
    json!({ "inlineData": { "mimeType": mime_type, "data": data } })
}

fn content(role: &str, parts: Vec<JsonValue>) -> JsonValue {
    let mut object = JsonObject::new();
    object.insert("role".into(), role.into());
    object.insert("parts".into(), JsonValue::Array(parts));
    JsonValue::Object(object)
}

/// `transform_messages` already downgrades cross-model thoughts to plain
/// text and removes their signatures. Only validate the remaining bytes.
fn assistant_part(block: &AssistantContentBlock, model: &Model) -> Option<JsonValue> {
    let mut part = JsonObject::new();
    let (text, signature) = match block {
        AssistantContentBlock::Text(text) => (Some(&*text.text), text.text_signature.as_deref()),
        AssistantContentBlock::Thinking(thinking) => {
            part.insert("thought".into(), true.into());
            (
                Some(&*thinking.thinking),
                thinking.thinking_signature.as_deref(),
            )
        }
        AssistantContentBlock::ToolCall(call) => {
            let mut function_call = JsonObject::new();
            function_call.insert("name".into(), call.name.clone().into());
            function_call.insert("args".into(), JsonValue::Object(call.arguments.clone()));
            if requires_tool_call_id(model) {
                function_call.insert("id".into(), call.id.clone().into());
            }
            part.insert("functionCall".into(), JsonValue::Object(function_call));
            (None, call.thought_signature.as_deref())
        }
    };
    let signature = signature.filter(|s| is_valid_thought_signature(s));
    if let Some(text) = text {
        // A signed empty part must be echoed back to preserve the reasoning chain.
        if signature.is_none() && js_trim(text).is_empty() {
            return None;
        }
        part.insert("text".into(), sanitize_surrogates(text).into());
    }
    if let Some(signature) = signature {
        part.insert("thoughtSignature".into(), signature.into());
    }
    Some(JsonValue::Object(part))
}

/// Convert internal messages to Gemini `Content[]` format.
#[must_use]
pub fn convert_messages(model: &Model, context: &TranscriptContext) -> Vec<JsonValue> {
    // Gemini has no mid-conversation system messages; the leading prompt is
    // sent as systemInstruction.
    let collapsed = collapse_system_messages(context.clone());
    convert_collapsed_messages(model, &collapsed)
}

pub(super) fn convert_collapsed_messages(
    model: &Model,
    collapsed: &TranscriptContext,
) -> Vec<JsonValue> {
    let conversation = without_initial_system_message(collapsed.messages());
    let normalize_tool_call_id = |id: &str, _model: &Model, _source: &AssistantMessage| -> String {
        if requires_tool_call_id(model) {
            sanitize_tool_call_id(id)
        } else {
            id.to_owned()
        }
    };
    let transformed = transform_messages(conversation, model, Some(&normalize_tool_call_id));

    let mut contents: Vec<JsonValue> = Vec::new();
    for message in &transformed {
        match message {
            Message::User(user) => contents.extend(convert_user(user)),
            Message::Assistant(assistant) => {
                let parts: Vec<_> = assistant
                    .content
                    .iter()
                    .filter_map(|block| assistant_part(block, model))
                    .collect();
                if !parts.is_empty() {
                    contents.push(content("model", parts));
                }
            }
            Message::ToolResult(result) => convert_tool_result(model, result, &mut contents),
            Message::System(_) => {}
        }
    }
    contents
}

fn convert_user(user: &UserMessage) -> Option<JsonValue> {
    match &user.content {
        UserContent::Text(text) => Some(content(
            "user",
            vec![json!({ "text": sanitize_surrogates(text) })],
        )),
        UserContent::Blocks(blocks) => {
            let parts: Vec<JsonValue> = blocks
                .iter()
                .map(|item| match item {
                    UserContentBlock::Text(text) => {
                        json!({ "text": sanitize_surrogates(&text.text) })
                    }
                    UserContentBlock::Image(image) => {
                        inline_data_part(&image.mime_type, &image.data)
                    }
                })
                .collect();
            (!parts.is_empty()).then(|| content("user", parts))
        }
    }
}

fn convert_tool_result(model: &Model, result: &ToolResultMessage, contents: &mut Vec<JsonValue>) {
    let text_result = result.content.content_text("\n");
    // Non-vision images have already been replaced by transform_messages.
    let mut image_parts: Vec<_> = result
        .content
        .iter()
        .filter_map(|block| match block {
            UserContentBlock::Image(image) => Some(inline_data_part(&image.mime_type, &image.data)),
            UserContentBlock::Text(_) => None,
        })
        .collect();
    // Images nest inside functionResponse.parts unless the rulebook says
    // the model takes them in a separate user image turn (Gemini < 3).
    let multimodal_response = supports_multimodal_function_response(model);

    // "output" key for success, "error" key for errors.
    let response_value = if text_result.is_empty() && !image_parts.is_empty() {
        "(see attached image)".to_owned()
    } else {
        text_result.into_owned()
    };
    let key = if result.is_error { "error" } else { "output" };
    let mut response = JsonObject::new();
    response.insert(key.into(), response_value.into());
    let mut function_response = JsonObject::new();
    function_response.insert("name".into(), result.tool_name.clone().into());
    function_response.insert("response".into(), JsonValue::Object(response));
    if multimodal_response && !image_parts.is_empty() {
        function_response.insert(
            "parts".into(),
            JsonValue::Array(std::mem::take(&mut image_parts)),
        );
    }
    if requires_tool_call_id(model) {
        function_response.insert("id".into(), result.tool_call_id.clone().into());
    }
    let mut part = JsonObject::new();
    part.insert(
        "functionResponse".into(),
        JsonValue::Object(function_response),
    );
    let function_response_part = JsonValue::Object(part);

    // Cloud Code Assist API requires all function responses in a single user
    // turn: merge into the last content when it is a user turn with function
    // responses.
    // Only this function creates functionResponse turns, and every part
    // of such a turn is a functionResponse.
    let merge_target = contents
        .last_mut()
        .and_then(|last| last.get_mut("parts"))
        .and_then(JsonValue::as_array_mut)
        .filter(|parts| {
            parts
                .first()
                .is_some_and(|part| part.get("functionResponse").is_some())
        });
    match merge_target {
        Some(parts) => parts.push(function_response_part),
        None => contents.push(content("user", vec![function_response_part])),
    }

    // For Gemini < 3, add images in a separate user message.
    if !image_parts.is_empty() {
        let mut parts = vec![json!({ "text": "Tool result image:" })];
        parts.extend(image_parts);
        contents.push(content("user", parts));
    }
}
