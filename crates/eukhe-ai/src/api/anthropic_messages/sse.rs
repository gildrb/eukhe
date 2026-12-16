//! Raw SSE decoding of the Anthropic Messages stream: TS `iterateSseMessages`
//! and `iterateAnthropicEvents`.

use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::JsonValue;

use super::tags::EventType;
use super::StreamFailure;
use crate::api::sse::{Decoder, Dialect, ServerSentEvent};
use crate::utils::diagnostics::{type_error, ErrorObject};
use crate::utils::json_parse::parse_json_with_repair;
use crate::utils::stream_failure::{
    classify_stream_failure, stream_failure_message, truncate_raw_payload, ProviderError,
    StreamFailureError, StreamFailureInfo,
};
use crate::utils::wire_type::parse_tag;

/// Iterates the parsed Anthropic message events of a streaming response
/// (TS `iterateAnthropicEvents`).
pub(crate) struct AnthropicEvents {
    response: reqwest::Response,
    decoder: Option<Decoder>,
    signal: Option<AbortSignal>,
}

fn aborted_error() -> StreamFailure {
    StreamFailure::message("Request was aborted")
}

impl AnthropicEvents {
    pub(crate) fn new(response: reqwest::Response, signal: Option<AbortSignal>) -> Self {
        Self {
            response,
            decoder: Some(Decoder::new(Dialect::Anthropic)),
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
        while let Some(decoder) = &mut self.decoder {
            // Buffered events precede cancellation of the next body read.
            if let Some(event) = decoder.next() {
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
            let Some(bytes) =
                chunk.map_err(|error| StreamFailure::plain(type_error(error.to_string())))?
            else {
                return Ok(self.decoder.take().and_then(Decoder::finish));
            };
            decoder.append(&bytes);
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
        let mut decoder = Decoder::new(Dialect::Anthropic);
        let mut events = Vec::new();
        for chunk in chunks {
            decoder.append(chunk.as_bytes());
            events.extend(std::iter::from_fn(|| decoder.next()));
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
