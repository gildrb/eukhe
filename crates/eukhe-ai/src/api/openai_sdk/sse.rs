//! `Stream.fromSSEResponse` of the `openai` SDK: line decoding, SSE record
//! decoding, `[DONE]`, JSON parsing, and `APIError` for error payloads.
//! Aborting the request signal ends the stream silently (the SDK swallows
//! transport abort errors).

use crate::utils::abort::abort_wait;
use crate::utils::js::js_truthy;
use std::collections::VecDeque;

use bytes::Bytes;
use eukhe_chord::context::AbortSignal;
use futures::stream::BoxStream;
use futures::StreamExt;
use reqwest::header::HeaderMap;

use super::api_error;
use crate::types::JsonValue;
use crate::utils::diagnostics::{type_error, ErrorObject, Thrown};

/// Parsed SSE JSON payloads; errors are the SDK's thrown errors.
pub(crate) type SseEventStream = BoxStream<'static, Result<JsonValue, Thrown>>;

/// One decoded server-sent event (TS `ServerSentEvent`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServerSentEvent {
    pub event: Option<String>,
    pub data: String,
}

/// TS `LineDecoder`: splits bytes into lines at `\n`, `\r`, or `\r\n`.
#[derive(Debug, Default)]
pub(crate) struct LineDecoder {
    buffer: Vec<u8>,
}

impl LineDecoder {
    pub(crate) fn decode(&mut self, chunk: &[u8]) -> Vec<String> {
        self.buffer.extend_from_slice(chunk);
        let mut lines = Vec::new();
        let mut start = 0;
        let mut index = 0;
        while index < self.buffer.len() {
            match self.buffer[index] {
                b'\n' => {
                    lines.push(String::from_utf8_lossy(&self.buffer[start..index]).into_owned());
                    index += 1;
                    start = index;
                }
                b'\r' => {
                    // A trailing `\r` may be the first half of `\r\n`.
                    if index + 1 == self.buffer.len() {
                        break;
                    }
                    lines.push(String::from_utf8_lossy(&self.buffer[start..index]).into_owned());
                    // A `\r\n` pair is one line ending; a lone `\r` is one byte.
                    index += 1 + usize::from(self.buffer[index + 1] == b'\n');
                    start = index;
                }
                _ => index += 1,
            }
        }
        self.buffer.drain(..start);
        lines
    }

    pub(crate) fn flush(&mut self) -> Vec<String> {
        let mut text = std::mem::take(&mut self.buffer);
        // A non-empty buffer yields one line; a trailing lone `\r` is not a
        // line ending.
        (!text.is_empty())
            .then(|| {
                if text.ends_with(b"\r") {
                    text.pop();
                }
                String::from_utf8_lossy(&text).into_owned()
            })
            .into_iter()
            .collect()
    }
}

/// TS `SSEDecoder`.
#[derive(Debug, Default)]
pub(crate) struct SseDecoder {
    data: Vec<String>,
    event: Option<String>,
}

impl SseDecoder {
    pub(crate) fn decode(&mut self, line: &str) -> Option<ServerSentEvent> {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.is_empty() {
            // `!this.event && !this.data.length`: an empty event name is falsy.
            if self.event.as_deref().is_none_or(str::is_empty) && self.data.is_empty() {
                return None;
            }
            let sse = ServerSentEvent {
                event: self.event.take(),
                data: self.data.join("\n"),
            };
            self.data.clear();
            return Some(sse);
        }
        // A comment (`:…`) and an unknown field carry no event state: the
        // field name is empty or matches neither `event` nor `data`.
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        if field == "event" {
            self.event = Some(value.to_owned());
        } else if field == "data" {
            self.data.push(value.to_owned());
        }
        None
    }

    pub(crate) fn flush(&mut self) -> Option<ServerSentEvent> {
        self.decode("")
    }
}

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
    lines: LineDecoder,
    decoder: SseDecoder,
    pending: VecDeque<ServerSentEvent>,
    headers: HeaderMap,
    signal: Option<AbortSignal>,
    body_done: bool,
    finished: bool,
}

impl SseState {
    fn aborted(&self) -> bool {
        self.signal.as_ref().is_some_and(AbortSignal::aborted)
    }

    fn push_lines(&mut self, lines: Vec<String>) {
        self.pending.extend(
            lines
                .into_iter()
                .filter_map(|line| self.decoder.decode(&line)),
        );
    }

    /// Next chunk of the body, or `None` at its end or on abort.
    /// `abort_wait` never resolves without a signal, so one select covers
    /// both cases; an already-aborted signal resolves at once.
    async fn next_chunk(&mut self) -> Option<Result<Bytes, reqwest::Error>> {
        tokio::select! {
            () = abort_wait(self.signal.as_ref()) => None,
            chunk = self.bytes.next() => chunk,
        }
    }

    async fn next_item(&mut self) -> Option<Result<JsonValue, Thrown>> {
        loop {
            if self.finished || self.aborted() {
                return None;
            }
            if let Some(sse) = self.pending.pop_front() {
                let outcome = handle_event(&sse, &self.headers);
                match outcome {
                    Ok(Some(item)) => return Some(Ok(item)),
                    // `[DONE]` or an error ends the stream.
                    outcome => {
                        self.finished = true;
                        return outcome.transpose();
                    }
                }
            }
            if self.body_done {
                self.finished = true;
                return None;
            }
            match self.next_chunk().await {
                Some(Ok(chunk)) => {
                    let lines = self.lines.decode(&chunk);
                    self.push_lines(lines);
                }
                Some(Err(_)) if self.aborted() => return None,
                Some(Err(_)) => {
                    // undici's error for a body that breaks off mid-stream.
                    self.finished = true;
                    return Some(Err(type_error("terminated")));
                }
                None => {
                    if self.aborted() {
                        return None;
                    }
                    let lines = self.lines.flush();
                    self.push_lines(lines);
                    self.pending.extend(self.decoder.flush());
                    self.body_done = true;
                }
            }
        }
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
        lines: LineDecoder::default(),
        decoder: SseDecoder::default(),
        pending: VecDeque::new(),
        headers,
        signal,
        body_done: false,
        finished: false,
    };
    futures::stream::unfold(state, |mut state| async move {
        let item = state.next_item().await?;
        Some((item, state))
    })
    .boxed()
}
