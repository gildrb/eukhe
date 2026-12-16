//! `Stream.fromSSEResponse` of the `openai` SDK: line decoding, SSE record
//! decoding, `[DONE]`, JSON parsing, and `APIError` for error payloads.
//! Aborting the request signal ends the stream silently (the SDK swallows
//! transport abort errors).

use bytes::Bytes;
use eukhe_chord::context::AbortSignal;
use futures::stream::BoxStream;
use futures::StreamExt;
use reqwest::header::HeaderMap;

use super::api_error;
use crate::api::sse::{Decoder, Dialect, ServerSentEvent};
use crate::types::JsonValue;
use crate::utils::abort::abort_wait;
use crate::utils::diagnostics::{type_error, ErrorObject, Thrown};
use crate::utils::js::js_truthy;

/// Parsed SSE JSON payloads; errors are the SDK's thrown errors.
pub(crate) type SseEventStream = BoxStream<'static, Result<JsonValue, Thrown>>;

/// `SyntaxError` for an unparseable SSE payload.
fn malformed_json_error() -> Thrown {
    ErrorObject::named(
        "SyntaxError",
        "Error reading response: malformed server-sent event JSON.",
    )
    .thrown()
}

/// Turns one SSE record into the SDK's yielded item or thrown error.
/// `Ok(None)` is the `[DONE]` sentinel.
fn handle_event(sse: &ServerSentEvent, headers: &HeaderMap) -> Result<Option<JsonValue>, Thrown> {
    if sse.data == "[DONE]" {
        return Ok(None);
    }
    let data: JsonValue = serde_json::from_str(&sse.data).map_err(|_| malformed_json_error())?;
    // Both error payloads become the SDK's `APIError`.
    let error_thrown =
        |error: JsonValue| api_error(None, Some(error), None, Some(headers.clone())).thrown();
    match sse.event.as_deref() {
        Some(event) if event.starts_with("thread.") => {
            let mut item = serde_json::Map::new();
            item.insert("event".to_owned(), JsonValue::String(event.to_owned()));
            item.insert("data".to_owned(), data);
            Ok(Some(JsonValue::Object(item)))
        }
        Some("error") => {
            // `data?.error ?? data`
            let error = data
                .get("error")
                .filter(|inner| !inner.is_null())
                .cloned()
                .unwrap_or(data);
            Err(error_thrown(error))
        }
        _ => {
            if let Some(error) = data.get("error").filter(|error| js_truthy(error)) {
                return Err(error_thrown(error.clone()));
            }
            Ok(Some(data))
        }
    }
}

struct SseState {
    bytes: BoxStream<'static, Result<Bytes, reqwest::Error>>,
    decoder: Option<Decoder>,
    headers: HeaderMap,
    signal: Option<AbortSignal>,
}

impl SseState {
    async fn next_item(&mut self) -> Option<Result<JsonValue, Thrown>> {
        let signal = self.signal.as_ref();
        let event = loop {
            let decoder = self.decoder.as_mut()?;
            if let Some(event) = decoder.next() {
                break event;
            }
            if signal.is_some_and(AbortSignal::aborted) {
                return None;
            }
            let chunk = tokio::select! {
                () = abort_wait(signal) => return None,
                chunk = self.bytes.next() => chunk,
            };
            match chunk {
                Some(Ok(bytes)) => decoder.append(&bytes),
                Some(Err(_)) | None if signal.is_some_and(AbortSignal::aborted) => return None,
                Some(Err(_)) => return Some(Err(type_error("terminated"))),
                None => break self.decoder.take()?.finish()?,
            }
        };
        // Abort suppresses even buffered records, including the EOF flush.
        if signal.is_some_and(AbortSignal::aborted) {
            return None;
        }
        handle_event(&event, &self.headers).transpose()
    }
}

/// Decode a streamed body into the SDK's SSE item stream.
pub(crate) fn sse_json_stream(
    bytes: BoxStream<'static, Result<Bytes, reqwest::Error>>,
    headers: HeaderMap,
    signal: Option<AbortSignal>,
) -> SseEventStream {
    let state = SseState {
        bytes,
        decoder: Some(Decoder::new(Dialect::OpenAi)),
        headers,
        signal,
    };
    futures::stream::unfold(state, |mut state| async move {
        let item = state.next_item().await?;
        // Yield errors once, keeping the body alive until the stream is polled or dropped.
        if item.is_err() {
            state.decoder = None;
        }
        Some((item, state))
    })
    .boxed()
}
