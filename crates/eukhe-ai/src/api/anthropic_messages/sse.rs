use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::JsonValue;

use super::client::operation_or_abort;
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
    let primary = self.response.headers().get("request-id");
    let alternate = self.response.headers().get("x-request-id");
    primary.or(alternate).and_then(|value| value.to_str().ok())
  }

  /// Keep the raw provider payload as the thrown message. The diagnostic
  /// uses its error details and falls back to the response's request id.
  fn sse_failure(&self, data: String) -> StreamFailure {
    let parsed = parse_json_with_repair(&data);
    let (error_type, detail, request_id) = if let Ok(value) = &parsed {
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
    } else {
      (None, Some(data.as_str()), None)
    };
    let fallback_request_id = self.request_id();
    let info = StreamFailureInfo {
      kind: classify_stream_failure(error_type, None),
      provider_error_type: error_type.map(str::to_owned),
      request_id: request_id.or(fallback_request_id).map(str::to_owned),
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
      let chunk = operation_or_abort(self.response.chunk(), self.signal.as_ref())
        .await
        .ok_or_else(aborted_error)?;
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
    loop {
      let Some(sse) = self.next_sse().await? else {
        return Ok(None);
      };
      let Some(event_type) = sse.event.as_deref().and_then(parse_tag::<EventType>) else {
        continue;
      };
      if matches!(event_type, EventType::Error) {
        return Err(self.sse_failure(sse.data));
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
  }
}

#[cfg(test)]
#[path = "sse_tests.rs"]
mod tests;
