//! The `pi-messages` wire API. Port of `api/pi-messages.ts`.
//!
//! Streams pi's own message protocol directly to a backend: the request is a
//! single POST of `{ model, context, options }` to `<baseUrl>/messages`, the
//! response is an SSE stream of serialized assistant-message events plus a
//! terminal `done`/`error` event. This is the wire protocol spoken by the
//! Radius gateway, but any backend implementing it can be used, e.g. via a
//! models.json custom provider with `"api": "pi-messages"`.
//!
//! API-specific options (TS `PiMessagesOptions`) arrive in
//! [`ProviderStreamOptions::extra`]: `reasoning` (a thinking level),
//! `toolChoice` (`"auto" | "none" | "required" | { type: "function",
//! function: { name } }`), and `debug` (ask the backend for debug metadata,
//! e.g. routing response headers). They are forwarded as the JSON given.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, LazyLock};

use eukhe_chord::json::utf16_prefix;
use eukhe_types::pi_ai::{
    AssistantContentBlock, AssistantMessage, AssistantMessageDiagnostic, AssistantMessageEvent,
    CacheRetention, DiagnosticCode, DiagnosticKind, DoneReason, ErrorReason, JsonObject, JsonValue,
    Model, Partial, ProviderEnv, StopReason, TextContent, ThinkingContent, ToolCall, ToolChoice,
    TranscriptContext, Usage,
};
use futures::future::BoxFuture;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::Deserialize;

use super::ProviderStreams;
use crate::types::{ProviderStreamOptions, SimpleStreamOptions, StreamOptions};
use crate::utils::diagnostics::{
    append_assistant_message_diagnostic, create_assistant_message_diagnostic, thrown, type_error,
    ErrorObject, Thrown,
};
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::headers::provider_headers_to_record;
use crate::utils::js::{js_number_value, js_trim, js_truthy, json_stringify, utf16_len};
use crate::utils::json_parse::{json_parse, parse_streaming_json_object};
use crate::utils::now_ms;
use crate::utils::provider_env::get_provider_env_value;
use crate::utils::utf8_stream::Utf8StreamDecoder;

/// The process-wide client behind the default `fetch` (TS `globalThis.fetch`).
static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);

const MAX_DIAGNOSTIC_STRING_LENGTH: usize = 8192;

/// TS `PiMessagesOptions`: the shared stream options plus the pi-messages
/// keys of [`ProviderStreamOptions::extra`].
#[derive(Clone, Default)]
struct PiMessagesOptions {
    stream: StreamOptions,
    reasoning: Option<JsonValue>,
    tool_choice: Option<JsonValue>,
    debug: bool,
}

impl PiMessagesOptions {
    fn from_provider_options(options: ProviderStreamOptions) -> Self {
        let ProviderStreamOptions { stream, mut extra } = options;
        Self {
            stream,
            reasoning: extra.remove("reasoning"),
            tool_choice: extra.remove("toolChoice"),
            debug: extra.remove("debug").is_some_and(|debug| js_truthy(&debug)),
        }
    }
}

/// TS `PiMessagesRewriteImpact`: impact summary of a server-side message
/// rewrite (e.g. a gateway policy), kept as the JSON object sent.
type PiMessagesRewriteImpact = JsonObject;

/// TS `PiMessagesEvent`: a serialized assistant-message event as sent by a
/// pi-messages backend.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all_fields = "camelCase")]
enum PiMessagesEvent {
    #[serde(rename = "start")]
    Start,
    #[serde(rename = "text_start")]
    TextStart { content_index: usize },
    #[serde(rename = "text_delta")]
    TextDelta { content_index: usize, delta: String },
    #[serde(rename = "text_end")]
    TextEnd {
        content_index: usize,
        content: String,
        content_signature: Option<String>,
    },
    #[serde(rename = "thinking_start")]
    ThinkingStart { content_index: usize },
    #[serde(rename = "thinking_delta")]
    ThinkingDelta { content_index: usize, delta: String },
    #[serde(rename = "thinking_end")]
    ThinkingEnd {
        content_index: usize,
        content: String,
        content_signature: Option<String>,
        redacted: Option<bool>,
    },
    #[serde(rename = "toolcall_start")]
    ToolCallStart {
        content_index: usize,
        id: String,
        tool_name: String,
    },
    #[serde(rename = "toolcall_delta")]
    ToolCallDelta { content_index: usize, delta: String },
    #[serde(rename = "toolcall_end")]
    ToolCallEnd {
        content_index: usize,
        tool_call: JsonObject,
    },
    #[serde(rename = "done")]
    Done {
        reason: DoneReason,
        usage: Usage,
        response_id: Option<String>,
        provider_thinking_level: Option<String>,
        rewrite: Option<PiMessagesRewriteImpact>,
    },
    #[serde(rename = "error")]
    Error {
        reason: ErrorReason,
        usage: Usage,
        error_message: Option<String>,
        response_id: Option<String>,
        provider_thinking_level: Option<String>,
        rewrite: Option<PiMessagesRewriteImpact>,
    },
}

/// A failure of one pi-messages request (TS `catch (error)`).
enum PiMessagesFailure {
    /// TS `PiMessagesResponseError`: a non-2xx response, with its
    /// `diagnosticDetails`.
    Response {
        error: Thrown,
        diagnostic_details: JsonObject,
    },
    /// Any other thrown value.
    Thrown(Thrown),
}

impl From<Thrown> for PiMessagesFailure {
    fn from(error: Thrown) -> Self {
        Self::Thrown(error)
    }
}

/// TS `new Error(message)`.
fn error(message: impl Into<String>) -> PiMessagesFailure {
    PiMessagesFailure::Thrown(ErrorObject::new(message).thrown())
}

/// TS `parsePiMessagesErrorBody`: the parsed body when it is an object whose
/// `error` is a non-array object.
fn parse_pi_messages_error_body(body: &str) -> Option<JsonObject> {
    match json_parse(body).ok()? {
        JsonValue::Object(parsed) if parsed.get("error").is_some_and(JsonValue::is_object) => {
            Some(parsed)
        }
        _ => None,
    }
}

fn truncate_diagnostic_string(value: &str) -> String {
    if utf16_len(value) > MAX_DIAGNOSTIC_STRING_LENGTH {
        format!("{}…", utf16_prefix(value, MAX_DIAGNOSTIC_STRING_LENGTH))
    } else {
        value.to_owned()
    }
}

fn error_string_field<'a>(error_body: Option<&'a JsonObject>, key: &str) -> Option<&'a str> {
    error_body?.get("error")?.get(key)?.as_str()
}

/// TS `createPiMessagesResponseError`.
fn create_pi_messages_response_error(
    model: &Model,
    url: &reqwest::Url,
    status: u16,
    status_text: &str,
    body: &str,
) -> PiMessagesFailure {
    let error_body = parse_pi_messages_error_body(body);
    let message = error_string_field(error_body.as_ref(), "message");
    let code = error_string_field(error_body.as_ref(), "code");
    let suffix = message.unwrap_or(body);
    let code_suffix = code
        .filter(|code| !code.is_empty())
        .map_or_default(|code| format!(" ({code})"));
    let mut error = ErrorObject::named(
        "PiMessagesResponseError",
        format!("{status} {status_text}: {suffix}{code_suffix}"),
    );
    if let Some(code) = code {
        error = error.with_code(DiagnosticCode::String(code.to_owned()));
    }

    let mut details = JsonObject::new();
    details.insert("version".into(), 1.into());
    details.insert("provider".into(), model.provider.as_str().into());
    details.insert("model".into(), model.id.as_ref().into());
    details.insert("url".into(), url.to_string().into());
    details.insert("status".into(), status.into());
    details.insert("statusText".into(), status_text.into());
    // A parsed body always holds its `error` object (its parser returns one
    // only when `error` is an object); an unparsed one keeps the raw body.
    match error_body.as_ref().and_then(|parsed| parsed.get("error")) {
        Some(inner) => {
            details.insert("error".into(), inner.clone());
        }
        None => {
            details.insert("body".into(), truncate_diagnostic_string(body).into());
        }
    }
    details.insert("timestampMs".into(), now_ms().into());
    PiMessagesFailure::Response {
        error: error.thrown(),
        diagnostic_details: details,
    }
}

fn append_rewrite_diagnostic(message: &mut AssistantMessage, rewrite: Option<JsonObject>) {
    let Some(rewrite) = rewrite else {
        return;
    };
    append_assistant_message_diagnostic(
        message,
        AssistantMessageDiagnostic {
            kind: DiagnosticKind::PiMessagesRewrite,
            error: None,
            details: Some(rewrite),
        },
    );
}

fn create_empty_message(model: &Model, stop_reason: StopReason) -> AssistantMessage {
    AssistantMessage {
        content: Vec::new(),
        api: model.api.clone(),
        provider: model.provider.clone(),
        model: Arc::clone(&model.id),
        response_model: None,
        response_id: None,
        provider_thinking_level: None,
        thinking_level: None,
        diagnostics: None,
        usage: Usage::default(),
        stop_reason,
        deferred: None,
        error_message: None,
        raw_stop_reason: None,
        end_turn: None,
        timestamp: now_ms(),
        duration_ms: None,
        timing: None,
    }
}

/// TS `createEventConverter`: folds wire events into the partial message.
struct EventConverter {
    partial: AssistantMessage,
    /// The live partial of the converted events.
    live: Partial,
    tool_json: HashMap<usize, String>,
}

/// TS `Cannot read properties of undefined` for a missing content block.
fn missing_block(property: &str) -> Thrown {
    type_error(format!(
        "Cannot read properties of undefined (reading '{property}')"
    ))
}

fn wrong_block(index: usize, expected: &str) -> Thrown {
    type_error(format!("content block {index} is not a {expected} block"))
}

impl EventConverter {
    fn new(model: &Model) -> Self {
        let partial = create_empty_message(model, StopReason::Pending);
        Self {
            live: Partial::new(partial.clone()),
            partial,
            tool_json: HashMap::new(),
        }
    }

    /// TS `partial.content[index] = block`. JS arrays may grow sparse; a
    /// Rust transcript cannot hold holes, so an index past the end fails.
    fn set_block(&mut self, index: usize, block: AssistantContentBlock) -> Result<(), Thrown> {
        let content = &mut self.partial.content;
        match index.cmp(&content.len()) {
            std::cmp::Ordering::Less => content[index] = block,
            std::cmp::Ordering::Equal => content.push(block),
            std::cmp::Ordering::Greater => {
                return Err(type_error(format!(
                    "content index {index} is past the end of the partial message"
                )));
            }
        }
        Ok(())
    }

    fn text_block(&mut self, index: usize) -> Result<&mut TextContent, Thrown> {
        match self.partial.content.get_mut(index) {
            Some(AssistantContentBlock::Text(text)) => Ok(text),
            Some(AssistantContentBlock::Thinking(_) | AssistantContentBlock::ToolCall(_)) => {
                Err(wrong_block(index, "text"))
            }
            None => Err(missing_block("text")),
        }
    }

    fn thinking_block(&mut self, index: usize) -> Result<&mut ThinkingContent, Thrown> {
        match self.partial.content.get_mut(index) {
            Some(AssistantContentBlock::Thinking(thinking)) => Ok(thinking),
            Some(AssistantContentBlock::Text(_) | AssistantContentBlock::ToolCall(_)) => {
                Err(wrong_block(index, "thinking"))
            }
            None => Err(missing_block("thinking")),
        }
    }

    fn tool_call_block(
        content: &mut [AssistantContentBlock],
        index: usize,
    ) -> Result<&mut ToolCall, Thrown> {
        match content.get_mut(index) {
            Some(AssistantContentBlock::ToolCall(call)) => Ok(call),
            Some(AssistantContentBlock::Text(_) | AssistantContentBlock::Thinking(_)) => {
                Err(wrong_block(index, "tool call"))
            }
            None => Err(missing_block("arguments")),
        }
    }

    /// The shared update of a terminal event: the stop reason, usage and
    /// response id, the provider thinking level when the event names one,
    /// and a rewrite diagnostic when present.
    fn apply_terminal(
        &mut self,
        stop_reason: StopReason,
        usage: Usage,
        response_id: Option<String>,
        provider_thinking_level: Option<String>,
        rewrite: Option<JsonObject>,
    ) {
        self.partial.stop_reason = stop_reason;
        self.partial.usage = usage;
        self.partial.response_id = response_id;
        if provider_thinking_level.is_some() {
            self.partial.provider_thinking_level = provider_thinking_level;
        }
        append_rewrite_diagnostic(&mut self.partial, rewrite);
    }

    #[allow(clippy::too_many_lines)] // One arm per wire event, mirroring the TS switch.
    fn convert(&mut self, event: PiMessagesEvent) -> Result<AssistantMessageEvent, Thrown> {
        let event = match event {
            PiMessagesEvent::Done {
                reason,
                usage,
                response_id,
                provider_thinking_level,
                rewrite,
            } => {
                self.apply_terminal(
                    reason.into(),
                    usage,
                    response_id,
                    provider_thinking_level,
                    rewrite,
                );
                AssistantMessageEvent::Done {
                    reason,
                    message: self.partial.clone(),
                }
            }
            PiMessagesEvent::Error {
                reason,
                usage,
                error_message,
                response_id,
                provider_thinking_level,
                rewrite,
            } => {
                self.partial.error_message = error_message;
                self.apply_terminal(
                    reason.into(),
                    usage,
                    response_id,
                    provider_thinking_level,
                    rewrite,
                );
                AssistantMessageEvent::Error {
                    reason,
                    error: self.partial.clone(),
                }
            }
            PiMessagesEvent::Start => AssistantMessageEvent::Start {
                partial: self.live.clone(),
            },
            PiMessagesEvent::TextStart { content_index } => {
                self.set_block(
                    content_index,
                    AssistantContentBlock::Text(TextContent::new("")),
                )?;
                AssistantMessageEvent::TextStart {
                    content_index,
                    partial: self.live.clone(),
                }
            }
            PiMessagesEvent::TextDelta {
                content_index,
                delta,
            } => {
                let block = self.text_block(content_index)?;
                block.text = format!("{}{delta}", block.text).into();
                AssistantMessageEvent::TextDelta {
                    content_index,
                    delta,
                    partial: self.live.clone(),
                }
            }
            PiMessagesEvent::TextEnd {
                content_index,
                content,
                content_signature,
            } => {
                let block = self.text_block(content_index)?;
                block.text = Arc::from(content.as_str());
                block.text_signature = content_signature;
                AssistantMessageEvent::TextEnd {
                    content_index,
                    content,
                    partial: self.live.clone(),
                }
            }
            PiMessagesEvent::ThinkingStart { content_index } => {
                self.set_block(
                    content_index,
                    AssistantContentBlock::Thinking(ThinkingContent::default()),
                )?;
                AssistantMessageEvent::ThinkingStart {
                    content_index,
                    partial: self.live.clone(),
                }
            }
            PiMessagesEvent::ThinkingDelta {
                content_index,
                delta,
            } => {
                let block = self.thinking_block(content_index)?;
                block.thinking = format!("{}{delta}", block.thinking).into();
                AssistantMessageEvent::ThinkingDelta {
                    content_index,
                    delta,
                    partial: self.live.clone(),
                }
            }
            PiMessagesEvent::ThinkingEnd {
                content_index,
                content,
                content_signature,
                redacted,
            } => {
                let block = self.thinking_block(content_index)?;
                block.thinking = Arc::from(content.as_str());
                block.thinking_signature = content_signature;
                block.redacted = redacted;
                AssistantMessageEvent::ThinkingEnd {
                    content_index,
                    content,
                    partial: self.live.clone(),
                }
            }
            PiMessagesEvent::ToolCallStart {
                content_index,
                id,
                tool_name,
            } => {
                self.set_block(
                    content_index,
                    AssistantContentBlock::ToolCall(ToolCall {
                        id,
                        name: tool_name,
                        arguments: JsonObject::new(),
                        thought_signature: None,
                        namespace: None,
                    }),
                )?;
                self.tool_json.insert(content_index, String::new());
                AssistantMessageEvent::ToolCallStart {
                    content_index,
                    partial: self.live.clone(),
                }
            }
            PiMessagesEvent::ToolCallDelta {
                content_index,
                delta,
            } => {
                let block = Self::tool_call_block(&mut self.partial.content, content_index)?;
                let json = self.tool_json.entry(content_index).or_default();
                json.push_str(&delta);
                block.arguments = parse_streaming_json_object(Some(json));
                AssistantMessageEvent::ToolCallDelta {
                    content_index,
                    delta,
                    partial: self.live.clone(),
                }
            }
            PiMessagesEvent::ToolCallEnd {
                content_index,
                tool_call,
            } => {
                // TS `Object.assign(block, event.toolCall)`.
                let block = Self::tool_call_block(&mut self.partial.content, content_index)?;
                let JsonValue::Object(mut merged) =
                    serde_json::to_value(&*block).map_err(thrown)?
                else {
                    return Err(type_error("tool call block is not an object"));
                };
                merged.extend(tool_call);
                *block = serde_json::from_value(JsonValue::Object(merged)).map_err(thrown)?;
                let tool_call = block.clone();
                self.tool_json.remove(&content_index);
                AssistantMessageEvent::ToolCallEnd {
                    content_index,
                    tool_call,
                    partial: self.live.clone(),
                }
            }
        };
        if let Some(live) = event.partial() {
            live.publish(&self.partial, &event);
        }
        Ok(event)
    }
}

/// TS `parsePiMessagesEvent`: the first `data:` line of one SSE event.
fn parse_pi_messages_event(raw: &str) -> Result<Option<JsonValue>, Thrown> {
    let data = raw
        .split('\n')
        .find(|line| line.starts_with("data:"))
        .map(|line| js_trim(&line[5..]));
    match data {
        Some(data) if !data.is_empty() && data != "[DONE]" => {
            json_parse(data).map(Some).map_err(thrown)
        }
        Some(_) | None => Ok(None),
    }
}

async fn abortable<T, E>(
    signal: Option<&eukhe_chord::context::AbortSignal>,
    future: impl Future<Output = T>,
    cancelled: impl Fn(Thrown) -> E,
) -> Result<T, E> {
    let Some(signal) = signal else {
        return Ok(future.await);
    };
    signal.throw_if_aborted().map_err(&cancelled)?;
    tokio::select! {
        reason = signal.cancelled() => Err(cancelled(reason)),
        value = future => Ok(value),
    }
}

/// TS `readPiMessagesEvents`: the raw JSON events of the SSE body.
struct PiMessagesEventReader {
    response: reqwest::Response,
    signal: Option<eukhe_chord::context::AbortSignal>,
    decoder: Utf8StreamDecoder,
    buffer: String,
    body_done: bool,
}

impl PiMessagesEventReader {
    /// The next parsed event, `None` at the end of the body.
    async fn next_event(&mut self) -> Result<Option<JsonValue>, Thrown> {
        loop {
            while let Some(split) = self.buffer.find("\n\n") {
                let raw = self.buffer[..split].to_owned();
                self.buffer.drain(..split + 2);
                if let Some(event) = parse_pi_messages_event(&raw)? {
                    return Ok(Some(event));
                }
            }
            if self.body_done {
                if js_trim(&self.buffer).is_empty() {
                    return Ok(None);
                }
                let raw = std::mem::take(&mut self.buffer);
                return parse_pi_messages_event(&raw);
            }
            let Self {
                response, signal, ..
            } = self;
            let chunk = abortable(
                signal.as_ref(),
                async { response.chunk().await.map_err(terminated) },
                |reason| reason,
            )
            .await??;
            if let Some(bytes) = chunk {
                self.decoder.decode_into(&bytes, &mut self.buffer);
            } else {
                self.decoder.finish_into(&mut self.buffer);
                self.body_done = true;
            }
            self.buffer = self.buffer.replace("\r\n", "\n");
        }
    }
}

fn terminated(error: impl std::fmt::Display) -> Thrown {
    type_error(format!("terminated: {error}"))
}

/// TS `resolveCacheRetention`: backend defaults apply when unset; only the
/// legacy `PI_CACHE_RETENTION=long` env opt-in is mapped.
fn resolve_cache_retention(
    cache_retention: Option<CacheRetention>,
    env: Option<&ProviderEnv>,
) -> Option<CacheRetention> {
    if cache_retention.is_some() {
        return cache_retention;
    }
    (get_provider_env_value("PI_CACHE_RETENTION", env).as_deref() == Some("long"))
        .then_some(CacheRetention::Long)
}

/// TS `new URL(...)` of the base URL without trailing slashes plus `/messages`,
/// `searchParams.set("debug", "1")` when requested.
fn messages_url(base_url: &str, debug: bool) -> Result<reqwest::Url, Thrown> {
    let mut url = reqwest::Url::parse(&format!("{}/messages", base_url.trim_end_matches('/')))
        .map_err(|_| type_error("Invalid URL"))?;
    if debug {
        let retained: Vec<(String, String)> = url
            .query_pairs()
            .filter(|(name, _)| name != "debug")
            .map(|(name, value)| (name.into_owned(), value.into_owned()))
            .collect();
        url.query_pairs_mut()
            .clear()
            .extend_pairs(retained)
            .append_pair("debug", "1");
    }
    Ok(url)
}

fn upsert<K: PartialEq, V>(
    entries: &mut Vec<(K, V)>,
    key: K,
    value: V,
    merge: impl FnOnce(&mut V, V),
) {
    if let Some((_, existing)) = entries.iter_mut().find(|(existing, _)| *existing == key) {
        merge(existing, value);
    } else {
        entries.push((key, value));
    }
}

/// Request headers: the defaults spread with the caller's headers (an
/// object literal, so keys are exact-case), then combined per name like a
/// fetch `Headers` init.
fn request_headers(api_key: &str, options: &StreamOptions) -> Result<HeaderMap, Thrown> {
    let mut record: Vec<(String, String)> = vec![
        ("authorization".to_owned(), format!("Bearer {api_key}")),
        ("accept".to_owned(), "text/event-stream".to_owned()),
        ("content-type".to_owned(), "application/json".to_owned()),
    ];
    for (name, value) in
        provider_headers_to_record(&[options.request.headers.as_ref()]).unwrap_or_default()
    {
        upsert(&mut record, name, value, |existing, value| {
            *existing = value;
        });
    }
    let mut combined: Vec<(HeaderName, String)> = Vec::new();
    for (name, value) in record {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| type_error(format!("Invalid header name: {name}")))?;
        upsert(&mut combined, name, value, |existing, value| {
            existing.push_str(", ");
            existing.push_str(&value);
        });
    }
    let mut headers = HeaderMap::new();
    for (name, value) in combined {
        let value = HeaderValue::from_str(&value)
            .map_err(|_| type_error(format!("Invalid header value for {name}")))?;
        headers.insert(name, value);
    }
    Ok(headers)
}

/// Insert `value` under `key` only when it is present.
fn insert_if_some(map: &mut JsonObject, key: &str, value: Option<JsonValue>) {
    if let Some(value) = value {
        map.insert(key.into(), value);
    }
}

/// TS `JSON.stringify(payload)` input: `{ model, context, options }` with
/// undefined options omitted.
fn build_payload(
    model: &Model,
    context: &TranscriptContext,
    options: &PiMessagesOptions,
) -> Result<JsonValue, Thrown> {
    let stream = &options.stream;
    let mut request_options = JsonObject::new();
    insert_if_some(
        &mut request_options,
        "temperature",
        stream.temperature.map(js_number_value),
    );
    insert_if_some(
        &mut request_options,
        "maxTokens",
        stream.max_tokens.map(JsonValue::from),
    );
    insert_if_some(&mut request_options, "reasoning", options.reasoning.clone());
    let cache_retention =
        resolve_cache_retention(stream.cache_retention, stream.request.env.as_ref())
            .map(serde_json::to_value)
            .transpose()
            .map_err(thrown)?;
    insert_if_some(&mut request_options, "cacheRetention", cache_retention);
    insert_if_some(
        &mut request_options,
        "sessionId",
        stream.session_id.as_deref().map(JsonValue::from),
    );
    insert_if_some(
        &mut request_options,
        "toolChoice",
        options.tool_choice.clone(),
    );
    let mut payload = JsonObject::new();
    payload.insert("model".into(), model.id.as_ref().into());
    payload.insert(
        "context".into(),
        serde_json::to_value(context).map_err(thrown)?,
    );
    payload.insert("options".into(), JsonValue::Object(request_options));
    Ok(JsonValue::Object(payload))
}

fn default_fetch(
    request: reqwest::Request,
) -> BoxFuture<'static, Result<reqwest::Response, Thrown>> {
    Box::pin(async move {
        CLIENT
            .execute(request)
            .await
            .map_err(|error| type_error(format!("fetch failed: {error}")))
    })
}

/// The request body of TS `stream`, up to the first terminal event.
async fn run_stream(
    model: &Model,
    context: &TranscriptContext,
    options: &PiMessagesOptions,
    converter: &mut EventConverter,
    target: &AssistantMessageEventStream,
) -> Result<(), PiMessagesFailure> {
    let request_options = &options.stream.request;
    let Some(api_key) = request_options
        .api_key
        .as_deref()
        .filter(|key| !key.is_empty())
    else {
        return Err(error(format!(
            "No API key provided for provider \"{}\"",
            model.provider
        )));
    };

    let url = messages_url(&model.base_url, options.debug)?;
    let payload = request_options
        .apply_payload(model, build_payload(model, context, options)?)
        .await?;

    let mut request = reqwest::Request::new(reqwest::Method::POST, url.clone());
    *request.headers_mut() = request_headers(api_key, &options.stream)?;
    *request.body_mut() = Some(json_stringify(&payload).into());
    let exchange = match &request_options.fetch {
        Some(fetch) => fetch(request),
        None => default_fetch(request),
    };
    let signal = request_options.signal.clone();
    let response = abortable(signal.as_ref(), exchange, PiMessagesFailure::from).await??;

    request_options
        .notify_response(model, response.status().as_u16(), response.headers())
        .await?;

    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.map_err(terminated)?;
        return Err(create_pi_messages_response_error(
            model,
            &url,
            status.as_u16(),
            status.canonical_reason().unwrap_or_default(),
            &body,
        ));
    }

    let mut reader = PiMessagesEventReader {
        response,
        signal,
        decoder: Utf8StreamDecoder::default(),
        buffer: String::new(),
        body_done: false,
    };
    while let Some(raw_event) = reader.next_event().await? {
        if let Some(observer) = &options.stream.on_provider_stream_event {
            observer(&raw_event, model).await?;
        }
        let pi_event: PiMessagesEvent = serde_json::from_value(raw_event).map_err(thrown)?;
        let event = converter.convert(pi_event)?;
        let terminal = matches!(
            event,
            AssistantMessageEvent::Done { .. } | AssistantMessageEvent::Error { .. }
        );
        target.push(event);
        if terminal {
            return Ok(());
        }
    }

    Err(error(format!(
        "{} stream ended without a terminal event",
        model.provider
    )))
}

/// TS `createErrorEvent`: a fresh error message (the partial is dropped).
fn create_error_event(
    model: &Model,
    failure: &PiMessagesFailure,
    aborted: bool,
) -> AssistantMessageEvent {
    let reason = if aborted {
        ErrorReason::Aborted
    } else {
        ErrorReason::Error
    };
    let mut message = create_empty_message(model, reason.into());
    let error = match failure {
        PiMessagesFailure::Response { error, .. } | PiMessagesFailure::Thrown(error) => error,
    };
    message.error_message = Some(error.to_string());
    if let (
        false,
        PiMessagesFailure::Response {
            error,
            diagnostic_details,
        },
    ) = (aborted, failure)
    {
        append_assistant_message_diagnostic(
            &mut message,
            create_assistant_message_diagnostic(
                DiagnosticKind::Other("pi_messages_response_failure".into()),
                error,
                Some(diagnostic_details.clone()),
            ),
        );
    }
    AssistantMessageEvent::Error {
        reason,
        error: message,
    }
}

/// Streams a request with pi-messages options (TS `stream`). Must be called
/// inside a tokio runtime.
#[must_use]
pub fn stream(
    model: &Model,
    context: &TranscriptContext,
    options: ProviderStreamOptions,
) -> AssistantMessageEventStream {
    let stream = AssistantMessageEventStream::new();
    let options = PiMessagesOptions::from_provider_options(options);
    let model = model.clone();
    let context = context.clone();
    let target = stream.clone();
    tokio::spawn(async move {
        let mut converter = EventConverter::new(&model);
        if let Err(failure) = run_stream(&model, &context, &options, &mut converter, &target).await
        {
            let aborted = options
                .stream
                .request
                .signal
                .as_ref()
                .is_some_and(eukhe_chord::context::AbortSignal::aborted);
            target.push(create_error_event(&model, &failure, aborted));
        }
        target.end(None);
    });
    stream
}

/// TS `streamSimple`: the simple options with `reasoning` and `toolChoice`
/// forwarded. TS also forwards an untyped `debug` key; Rust
/// [`SimpleStreamOptions`] has no extra keys, so it is never set here.
#[must_use]
pub fn stream_simple(
    model: &Model,
    context: &TranscriptContext,
    options: SimpleStreamOptions,
) -> AssistantMessageEventStream {
    let mut extra = JsonObject::new();
    if let Some(reasoning) = options.reasoning {
        extra.insert("reasoning".into(), reasoning.as_str().into());
    }
    // The pi protocol's `toolChoice` is `"auto" | "none"`; it has no forced
    // choice, so a request that forces one leaves it unset.
    let tool_choice = match &options.tool_choice {
        Some(ToolChoice::Auto) => Some("auto"),
        Some(ToolChoice::None) => Some("none"),
        Some(ToolChoice::Required | ToolChoice::Tool(_)) | None => None,
    };
    tool_choice.inspect(|tool_choice| {
        extra.insert("toolChoice".into(), (*tool_choice).into());
    });
    stream(
        model,
        context,
        ProviderStreamOptions {
            stream: options.stream,
            extra,
        },
    )
}

/// The `pi-messages` API module.
#[must_use]
pub fn streams() -> ProviderStreams {
    ProviderStreams::immediate(stream, stream_simple)
}
