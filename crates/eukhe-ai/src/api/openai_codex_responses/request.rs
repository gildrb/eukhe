//! Request building: body, headers, account id, endpoint URLs, and the
//! service tier that the response names. Section of the port of
//! `api/openai-codex-responses.ts`.

use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use base64::Engine as _;
use eukhe_types::pi_ai::IndexMap;
use eukhe_types::pi_ai::{
    JsonObject, JsonValue, Model, ModelThinkingLevel, ProviderHeaders, TranscriptContext,
};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::json;

use crate::api::openai_responses::{get_compat, reasoning_off_effort, request_input, InputFormat};
use crate::capabilities::chatgpt::CLIENT_VERSION;
use crate::models::thinking_level_map;
use crate::utils::diagnostics::{type_error, ErrorObject, Thrown};
use crate::utils::js::{js_to_string, js_truthy};
use crate::utils::pi_user_agent::get_pi_user_agent;
use crate::utils::text::get_system_message_text;
use crate::utils::transcript::get_initial_system_message;

use super::CodexOptions;

const DEFAULT_CODEX_BASE_URL: &str = "https://chatgpt.com/backend-api";
const JWT_CLAIM_PATH: &str = "https://api.openai.com/auth";
/// The WebSocket beta header value.
pub(crate) const OPENAI_BETA_RESPONSES_WEBSOCKETS: &str = "responses_websockets=2026-02-06";

/// TS `buildRequestBody`.
pub(crate) fn build_request_body(
    model: &Model,
    context: &TranscriptContext,
    options: &CodexOptions,
    cache_session_id: Option<&str>,
    grammar_tool_input_properties: &IndexMap<String, String>,
) -> Result<JsonValue, Thrown> {
    let (messages, tools) = request_input(
        model,
        context,
        &get_compat(model),
        grammar_tool_input_properties,
        InputFormat::SeparateInstructions,
    )?;

    let instructions =
        get_initial_system_message(context.messages()).map_or_default(get_system_message_text);
    let mut body = JsonObject::new();
    body.insert("model".into(), json!(model.id));
    body.insert("store".into(), json!(false));
    body.insert("stream".into(), json!(true));
    body.insert(
        "instructions".into(),
        json!(if instructions.is_empty() {
            "You are a helpful assistant."
        } else {
            instructions.as_str()
        }),
    );
    body.insert("input".into(), JsonValue::Array(messages));
    body.insert(
        "text".into(),
        json!({ "verbosity": or_default(options.text_verbosity.as_ref(), "low") }),
    );
    body.insert("include".into(), json!(["reasoning.encrypted_content"]));
    insert_if_some(&mut body, cache_session_id, |body, cache_session_id| {
        body.insert("prompt_cache_key".into(), json!(cache_session_id));
    });
    body.insert(
        "tool_choice".into(),
        nullish_or(options.tool_choice.as_ref(), json!("auto")),
    );
    body.insert("parallel_tool_calls".into(), json!(true));

    insert_if_some(&mut body, options.temperature, |body, temperature| {
        body.insert(
            "temperature".into(),
            crate::utils::js::js_number_value(temperature),
        );
    });

    insert_if_some(
        &mut body,
        options.service_tier.as_ref(),
        |body, service_tier| {
            body.insert("service_tier".into(), service_tier.clone());
        },
    );

    tools.insert_into(&mut body)?;

    let reasoning_off = model.reasoning && options.disable_reasoning;
    let off_mapping = thinking_level_map(model).and_then(|map| map.get(&ModelThinkingLevel::Off));
    if let Some(reasoning_effort) = options.reasoning_effort.as_ref() {
        let effort: JsonValue = if reasoning_effort.as_str() == Some("none") {
            match off_mapping {
                None => json!("none"),
                Some(mapped) => mapped
                    .as_ref()
                    .map_or(JsonValue::Null, |mapped| json!(mapped)),
            }
        } else {
            // `model.thinkingLevelMap?.[effort] ?? effort`.
            reasoning_effort
                .as_str()
                .and_then(ModelThinkingLevel::parse)
                .and_then(|level| thinking_level_map(model)?.get(&level).cloned().flatten())
                .map_or_else(|| reasoning_effort.clone(), JsonValue::String)
        };
        if !effort.is_null() {
            body.insert(
                "reasoning".into(),
                json!({
                    "effort": effort,
                    "summary": nullish_or(options.reasoning_summary.as_ref(), json!("auto")),
                }),
            );
        }
    } else if reasoning_off {
        // Thinking turned off by the caller: the lowest offered effort goes
        // out as a requested effort, with its summary; `none` alone. A
        // request that names no level and does not turn reasoning off
        // sends no `reasoning`.
        if let Some(effort) = reasoning_off_effort(model) {
            let reasoning = if effort == "none" {
                json!({ "effort": effort })
            } else {
                json!({
                    "effort": effort,
                    "summary": nullish_or(options.reasoning_summary.as_ref(), json!("auto")),
                })
            };
            body.insert("reasoning".into(), reasoning);
        }
    }

    Ok(JsonValue::Object(body))
}

/// Inserts into `body` through `insert` when the option is present.
fn insert_if_some<T>(
    body: &mut JsonObject,
    value: Option<T>,
    insert: impl FnOnce(&mut JsonObject, T),
) {
    if let Some(value) = value {
        insert(body, value);
    }
}

/// `value || fallback` for an option that may be any JSON value.
fn or_default(value: Option<&JsonValue>, fallback: &str) -> JsonValue {
    value
        .filter(|value| js_truthy(value))
        .cloned()
        .unwrap_or_else(|| json!(fallback))
}

/// `value ?? fallback` (JSON `null` counts as nullish).
fn nullish_or(value: Option<&JsonValue>, fallback: JsonValue) -> JsonValue {
    value
        .filter(|value| !value.is_null())
        .cloned()
        .unwrap_or(fallback)
}

/// TS `resolveCodexServiceTier`.
pub(crate) fn resolve_codex_service_tier(
    response_service_tier: Option<&str>,
    request_service_tier: Option<&str>,
) -> Option<String> {
    let keep_request = response_service_tier == Some("default")
        && matches!(request_service_tier, Some("flex" | "priority"));
    keep_request
        .then_some(request_service_tier)
        .flatten()
        .or_else(|| response_service_tier.or(request_service_tier))
        .map(str::to_owned)
}

/// TS `resolveCodexUrl`.
pub(crate) fn resolve_codex_url(base_url: Option<&str>) -> String {
    let normalized = base_url
        .filter(|url| !url.trim().is_empty())
        .unwrap_or(DEFAULT_CODEX_BASE_URL)
        .trim_end_matches('/');
    if normalized.ends_with("/codex/responses") {
        return normalized.to_owned();
    }
    let root = normalized.strip_suffix("/codex").unwrap_or(normalized);
    format!("{root}/codex/responses")
}

/// TS `resolveCodexWebSocketUrl`.
pub(crate) fn resolve_codex_websocket_url(base_url: Option<&str>) -> Result<String, Thrown> {
    let mut url = url::Url::parse(&resolve_codex_url(base_url))
        .map_err(|error| type_error(format!("Invalid URL: {error}")))?;
    let websocket_scheme = ["https", "http"]
        .into_iter()
        .zip(["wss", "ws"])
        .find(|(scheme, _)| *scheme == url.scheme())
        .map(|(_, target)| target);
    if let Some(scheme) = websocket_scheme {
        // `https`↔`wss` and `http`↔`ws` are both special schemes, so the switch succeeds.
        let _ = url.set_scheme(scheme);
    }
    Ok(url.to_string())
}

/// TS `extractAccountId`.
pub(crate) fn extract_account_id(token: &str) -> Result<String, Thrown> {
    let failed = || ErrorObject::new("Failed to extract accountId from token").thrown();
    let payload = crate::auth::oauth::jwt_payload(token).ok_or_else(failed)?;
    // `atob`: forgiving base64 (padding optional, ASCII whitespace ignored).
    let engine = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    let compact;
    let encoded = if payload.bytes().any(|byte| byte.is_ascii_whitespace()) {
        compact = payload
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect::<Vec<_>>();
        compact.as_slice()
    } else {
        payload.as_bytes()
    };
    let bytes = engine.decode(encoded).map_err(|_| failed())?;
    // `atob` yields a binary string: one Latin-1 char per byte.
    let text: String = bytes.iter().map(|&byte| char::from(byte)).collect();
    let payload: JsonValue = serde_json::from_str(&text).map_err(|_| failed())?;
    let account_id = payload
        .get(JWT_CLAIM_PATH)
        .and_then(|claim| claim.get("chatgpt_account_id"))
        .filter(|value| js_truthy(value))
        .ok_or_else(failed)?;
    Ok(js_to_string(account_id))
}

fn header_name(name: &str) -> Result<HeaderName, Thrown> {
    HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| type_error(format!("Invalid header name: \"{name}\"")))
}

fn header_value(value: &str) -> Result<HeaderValue, Thrown> {
    HeaderValue::from_str(value)
        .map_err(|_| type_error(format!("Invalid header value: \"{value}\"")))
}

/// `headers.set(name, value)`.
pub(crate) fn set_header(headers: &mut HeaderMap, name: &str, value: &str) -> Result<(), Thrown> {
    headers.insert(header_name(name)?, header_value(value)?);
    Ok(())
}

/// TS `buildBaseCodexHeaders`.
fn build_base_codex_headers(
    init_headers: Option<&IndexMap<String, String>>,
    additional_headers: Option<&ProviderHeaders>,
    account_id: &str,
    token: &str,
) -> Result<HeaderMap, Thrown> {
    // Defaults first so model and caller headers can override them, matching the other providers.
    let mut headers = HeaderMap::new();
    set_header(&mut headers, "originator", "pi")?;
    set_header(&mut headers, "version", CLIENT_VERSION)?;
    set_header(&mut headers, "User-Agent", get_pi_user_agent())?;
    for (name, value) in init_headers.into_iter().flatten() {
        // `headers.set(key, value)` for each `Object.entries(initHeaders)`.
        set_header(&mut headers, name, value)?;
    }
    for (name, value) in additional_headers.into_iter().flatten() {
        match value {
            None => {
                headers.remove(header_name(name)?);
            }
            Some(value) => set_header(&mut headers, name, value)?,
        }
    }
    set_header(&mut headers, "Authorization", &format!("Bearer {token}"))?;
    set_header(&mut headers, "chatgpt-account-id", account_id)?;
    Ok(headers)
}

/// The headers of a backend request other than a response (the model
/// listing): the base headers for `token`'s account.
pub(crate) fn backend_headers(token: &str) -> Result<HeaderMap, Thrown> {
    let account_id = extract_account_id(token)?;
    build_base_codex_headers(None, None, &account_id, token)
}

/// TS `buildSSEHeaders`.
pub(crate) fn build_sse_headers(
    init_headers: Option<&IndexMap<String, String>>,
    additional_headers: Option<&ProviderHeaders>,
    account_id: &str,
    token: &str,
    session_id: Option<&str>,
) -> Result<HeaderMap, Thrown> {
    let mut headers =
        build_base_codex_headers(init_headers, additional_headers, account_id, token)?;
    set_header(&mut headers, "OpenAI-Beta", "responses=experimental")?;
    set_header(&mut headers, "accept", "text/event-stream")?;
    set_header(&mut headers, "content-type", "application/json")?;

    if let Some(session_id) = session_id.filter(|session_id| !session_id.is_empty()) {
        set_header(&mut headers, "session-id", session_id)?;
        set_header(&mut headers, "x-client-request-id", session_id)?;
    }

    Ok(headers)
}

/// TS `buildWebSocketHeaders`.
pub(crate) fn build_websocket_headers(
    init_headers: Option<&IndexMap<String, String>>,
    additional_headers: Option<&ProviderHeaders>,
    account_id: &str,
    token: &str,
    request_id: &str,
) -> Result<HeaderMap, Thrown> {
    let mut headers =
        build_base_codex_headers(init_headers, additional_headers, account_id, token)?;
    headers.remove("accept");
    headers.remove("content-type");
    headers.remove("openai-beta");
    set_header(
        &mut headers,
        "OpenAI-Beta",
        OPENAI_BETA_RESPONSES_WEBSOCKETS,
    )?;
    set_header(&mut headers, "x-client-request-id", request_id)?;
    set_header(&mut headers, "session-id", request_id)?;
    Ok(headers)
}
