//! Raw SSE decoding of the Anthropic Messages stream: TS `iterateSseMessages`
//! and `iterateAnthropicEvents`.

use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::JsonValue;

use super::tags::EventType;
use super::StreamFailure;
use crate::utils::diagnostics::{type_error, ErrorObject};
use crate::utils::json_parse::parse_json_with_repair;
use crate::utils::stream_failure::{
    classify_stream_failure, stream_failure_message, truncate_raw_payload, ProviderError,
    StreamFailureError, StreamFailureInfo,
};
use crate::utils::wire_type::parse_tag;

/// One decoded server-sent event (TS `ServerSentEvent`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServerSentEvent {
    pub(crate) event: Option<String>,
    pub(crate) data: String,
    pub(crate) raw: Vec<String>,
}

/// TS `SseDecoderState`.
#[derive(Debug, Default)]
struct SseDecoderState {
    event: Option<String>,
    data: Vec<String>,
    raw: Vec<String>,
}

fn flush_sse_event(state: &mut SseDecoderState) -> Option<ServerSentEvent> {
    // TS `!state.event`: an empty event name counts as absent.
    if state.event.as_deref().is_none_or(str::is_empty) && state.data.is_empty() {
        return None;
    }
    let event = ServerSentEvent {
        event: state.event.take(),
        data: state.data.join("\n"),
        raw: std::mem::take(&mut state.raw),
    };
    state.data.clear();
    Some(event)
}

/// Retain the raw line for diagnostics. A comment starts with `:`, so its
/// field name is empty and it has no effect on the event or data.
fn record_sse_line(bytes: &[u8], state: &mut SseDecoderState) {
    let line = String::from_utf8_lossy(bytes).into_owned();
    let (field_name, value) = line.split_once(':').unwrap_or((line.as_str(), ""));
    let value = value.strip_prefix(' ').unwrap_or(value);
    match field_name {
        "event" => state.event = Some(value.to_owned()),
        "data" => state.data.push(value.to_owned()),
        _ => {}
    }
    state.raw.push(line);
}

/// TS `consumeLine` on a byte buffer: the line before the first CR, LF, or
/// CRLF, and the number of bytes consumed. CR/LF never occur inside a UTF-8
/// multi-byte sequence, so splitting bytes equals splitting decoded text.
fn consume_line(buffer: &[u8]) -> Option<(&[u8], usize)> {
    let index = buffer
        .iter()
        .position(|&byte| byte == b'\r' || byte == b'\n')?;
    let mut next = index + 1;
    if buffer[index] == b'\r' && buffer.get(next) == Some(&b'\n') {
        next += 1;
    }
    Some((&buffer[..index], next))
}

/// Incremental SSE decoder over response body chunks (TS
/// `iterateSseMessages`, with `TextDecoder` replacement of invalid UTF-8).
#[derive(Debug, Default)]
pub(crate) struct SseDecoder {
    buffer: Vec<u8>,
    state: SseDecoderState,
}

impl SseDecoder {
    /// Feed one chunk; returns the events it completes.
    pub(crate) fn push(&mut self, mut chunk: &[u8]) -> Vec<ServerSentEvent> {
        let mut events = Vec::new();
        while let Some((line, consumed)) = consume_line(chunk) {
            chunk = &chunk[consumed..];
            if !self.buffer.is_empty() {
                self.buffer.extend_from_slice(line);
                record_sse_line(&self.buffer, &mut self.state);
                self.buffer.clear();
            } else if line.is_empty() {
                events.extend(flush_sse_event(&mut self.state));
            } else {
                record_sse_line(line, &mut self.state);
            }
        }
        self.buffer.extend_from_slice(chunk);
        events
    }

    /// End of body: the trailing partial line and any unterminated event.
    pub(crate) fn finish(&mut self) -> Option<ServerSentEvent> {
        if !self.buffer.is_empty() {
            record_sse_line(&self.buffer, &mut self.state);
            self.buffer.clear();
        }
        flush_sse_event(&mut self.state)
    }
}

/// Iterates the parsed Anthropic message events of a streaming response
/// (TS `iterateAnthropicEvents`).
pub(crate) struct AnthropicEvents {
    response: reqwest::Response,
    decoder: SseDecoder,
    /// Events remaining in the current chunk, or `None` after EOF.
    pending: Option<std::vec::IntoIter<ServerSentEvent>>,
    signal: Option<AbortSignal>,
}

fn aborted_error() -> StreamFailure {
    StreamFailure::message("Request was aborted")
}

impl AnthropicEvents {
    pub(crate) fn new(response: reqwest::Response, signal: Option<AbortSignal>) -> Self {
        Self {
            response,
            decoder: SseDecoder::default(),
            pending: Some(std::vec::IntoIter::default()),
            signal,
        }
    }

    pub(crate) fn request_id(&self) -> Option<&str> {
        self.response
            .headers()
            .get("request-id")
            .or_else(|| self.response.headers().get("x-request-id"))
            .and_then(|value| value.to_str().ok())
    }

    /// Keep the raw provider payload as the thrown message. The diagnostic
    /// uses its error details and falls back to the response's request id.
    fn sse_failure(&self, data: String) -> StreamFailure {
        let parsed = parse_json_with_repair(&data);
        let (error_type, detail, request_id) = match &parsed {
            Ok(value) => {
                let error = value.get("error");
                let field = |key: &str| {
                    error
                        .and_then(|error| error.get(key))
                        .and_then(JsonValue::as_str)
                };
                (
                    field("type"),
                    field("message"),
                    value.get("request_id").and_then(JsonValue::as_str),
                )
            }
            Err(_) => (None, Some(data.as_str()), None),
        };
        let info = StreamFailureInfo {
            kind: classify_stream_failure(error_type, None),
            provider_error_type: error_type.map(str::to_owned),
            request_id: request_id.or_else(|| self.request_id()).map(str::to_owned),
            raw: Some(truncate_raw_payload(&data)),
            ..StreamFailureInfo::unknown()
        };
        let message = stream_failure_message(&info, detail);
        StreamFailure {
            thrown: ErrorObject::new(data).thrown(),
            diagnostic: Box::new(ProviderError::StreamFailure(StreamFailureError {
                message,
                info,
            })),
        }
    }

    async fn next_sse(&mut self) -> Result<Option<ServerSentEvent>, StreamFailure> {
        while let Some(pending) = &mut self.pending {
            if let Some(event) = pending.next() {
                return Ok(Some(event));
            }
            if self.signal.as_ref().is_some_and(AbortSignal::aborted) {
                return Err(aborted_error());
            }
            let chunk = match &self.signal {
                Some(signal) => {
                    let token = signal.cancellation_token();
                    tokio::select! {
                        chunk = self.response.chunk() => chunk,
                        () = token.cancelled() => {
                            return Err(aborted_error());
                        }
                    }
                }
                None => self.response.chunk().await,
            };
            match chunk {
                Ok(Some(bytes)) => *pending = self.decoder.push(&bytes).into_iter(),
                Err(error) => {
                    return Err(StreamFailure::plain(type_error(error.to_string())));
                }
                Ok(None) => {
                    self.pending = None;
                    return Ok(self.decoder.finish());
                }
            }
        }
        Ok(None)
    }

    /// The next parsed message event; `None` at the end of the body.
    pub(crate) async fn next(&mut self) -> Result<Option<JsonValue>, StreamFailure> {
        while let Some(sse) = self.next_sse().await? {
            match sse.event.as_deref().and_then(parse_tag) {
                Some(EventType::Error) => return Err(self.sse_failure(sse.data)),
                None => continue,
                Some(
                    EventType::MessageStart
                    | EventType::MessageDelta
                    | EventType::MessageStop
                    | EventType::ContentBlockStart
                    | EventType::ContentBlockDelta
                    | EventType::ContentBlockStop,
                ) => {}
            }
            let event = parse_json_with_repair(&sse.data).map_err(|error| {
                StreamFailure::message(format!(
                    "Could not parse Anthropic SSE event {}: {error}; data={}; raw={}",
                    sse.event.as_deref().unwrap_or("null"),
                    sse.data,
                    sse.raw.join("\\n"),
                ))
            })?;
            return Ok(Some(event));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_all(chunks: &[&str]) -> Vec<ServerSentEvent> {
        let mut decoder = SseDecoder::default();
        let mut events = Vec::new();
        for chunk in chunks {
            events.extend(decoder.push(chunk.as_bytes()));
        }
        events.extend(decoder.finish());
        events
    }

    #[test]
    fn decodes_crlf_cr_and_split_chunks() {
        let events = decode_all(&[
            "event: a\r\ndata: 1\r",
            "\n\r\nevent:b\rdata:2\n",
            "\n: c\ndata: 3",
        ]);
        assert_eq!(
            events,
            vec![
                ServerSentEvent {
                    event: Some("a".into()),
                    data: "1".into(),
                    raw: vec!["event: a".into(), "data: 1".into()],
                },
                ServerSentEvent {
                    event: Some("b".into()),
                    data: "2".into(),
                    raw: vec!["event:b".into(), "data:2".into()],
                },
                ServerSentEvent {
                    event: None,
                    data: "3".into(),
                    raw: vec![": c".into(), "data: 3".into()],
                },
            ]
        );
    }
}
