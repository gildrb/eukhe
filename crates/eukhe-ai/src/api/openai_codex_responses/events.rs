//! Codex event mapping and SSE parsing. Section of the port of
//! `api/openai-codex-responses.ts`.

use bytes::Bytes;
use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::{AssistantMessage, AssistantMessageEvent, JsonValue, Model};
use futures::stream::{BoxStream, Stream, StreamExt};

use crate::api::openai_responses_shared::stream::Processor;
use crate::api::openai_responses_shared::tags::EventType;
use crate::api::openai_responses_shared::GrammarToolInputProperties;
use crate::quota::CredentialId;
use crate::utils::abort::registered_abort;
use crate::utils::diagnostics::Thrown;
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::js::{js_trim, json_stringify};
use crate::utils::text::join_with;
use crate::utils::utf8_stream::FrameReader;
use crate::utils::wire_type::parse_tag;

use super::errors::{
    aborted_error, codex_api_error, codex_protocol_error, provider_stream_event_callback_error,
};
use super::{responses_stream_options, CodexOptions};

/// A stream of parsed provider events.
pub(crate) type EventSource = BoxStream<'static, Result<JsonValue, Thrown>>;

const CODEX_RESPONSE_STATUSES: [&str; 6] = [
    "completed",
    "incomplete",
    "failed",
    "cancelled",
    "queued",
    "in_progress",
];

/// TS `extractCodexEventError`.
fn extract_codex_event_error(event: &JsonValue) -> Thrown {
    let nested = event.get("error");
    let string_field = |name: &str| {
        event.get(name).and_then(JsonValue::as_str).or_else(|| {
            nested
                .and_then(|nested| nested.get(name))
                .and_then(JsonValue::as_str)
        })
    };
    let code = string_field("code");
    let detail = string_field("message")
        .filter(|message| !message.is_empty())
        .or_else(|| code.filter(|code| !code.is_empty()))
        .map_or_else(|| json_stringify(event), str::to_owned);
    codex_api_error(format!("Codex error: {detail}"), code.map(str::to_owned))
}

/// Both transports feed the same Responses processor. `start` is once per
/// request, while the first accepted event belongs to one WebSocket attempt.
pub(super) struct CodexStream<'a> {
    pub model: &'a Model,
    pub options: &'a CodexOptions,
    pub grammar: &'a GrammarToolInputProperties,
    pub stream: &'a AssistantMessageEventStream,
    pub started: bool,
}

impl CodexStream<'_> {
    pub(super) fn emit_start(&mut self, output: &AssistantMessage) {
        if !self.started {
            self.started = true;
            self.stream
                .push_partial(output, |partial| AssistantMessageEvent::Start { partial });
        }
    }

    /// TS `mapCodexEvents`. Observe the raw frame before filtering it;
    /// provider errors don't start a WebSocket response.
    pub(super) async fn process(
        &mut self,
        mut source: EventSource,
        output: &mut AssistantMessage,
        mut websocket_started: Option<&mut bool>,
    ) -> Result<(), Thrown> {
        let credential = self
            .options
            .stream
            .request
            .api_key
            .as_deref()
            .map(CredentialId::of);
        let options = responses_stream_options(self.options, self.grammar);
        let mut processor = Processor::new(output, self.stream, self.model, &options);
        while let Some(event) = source.next().await {
            let mut event = event?;
            if let Some(callback) = &self.options.stream.on_provider_stream_event {
                // Keep callback failures out of the WebSocket retry and SSE fallback path.
                callback(&event, self.model)
                    .await
                    .map_err(|error| provider_stream_event_callback_error(&error))?;
            }
            let Some(tag) = event
                .get("type")
                .and_then(JsonValue::as_str)
                .filter(|tag| !tag.is_empty())
            else {
                continue;
            };
            let event_type = parse_tag(tag);
            match event_type {
                Some(EventType::Error) => return Err(extract_codex_event_error(&event)),
                Some(EventType::Failed) => {
                    let error = event
                        .get("response")
                        .and_then(|response| response.get("error"));
                    let code = error
                        .and_then(|error| error.get("code"))
                        .and_then(JsonValue::as_str)
                        .map(str::to_owned);
                    let message = error
                        .and_then(|error| error.get("message"))
                        .and_then(JsonValue::as_str)
                        .filter(|message| !message.is_empty())
                        .unwrap_or("Codex response failed");
                    return Err(codex_api_error(message.to_owned(), code));
                }
                Some(EventType::CodexRateLimits) => {
                    if let Some(credential) = &credential {
                        crate::quota::record_codex_frame(
                            self.model.provider.as_str(),
                            credential,
                            &event,
                        );
                    }
                }
                Some(
                    EventType::Created
                    | EventType::OutputItemAdded
                    | EventType::ReasoningSummaryTextDelta
                    | EventType::ReasoningTextDelta
                    | EventType::ReasoningSummaryPartDone
                    | EventType::OutputTextDelta
                    | EventType::RefusalDelta
                    | EventType::FunctionCallArgumentsDelta
                    | EventType::FunctionCallArgumentsDone
                    | EventType::CustomToolCallInputDelta
                    | EventType::CustomToolCallInputDone
                    | EventType::OutputItemDone
                    | EventType::Done
                    | EventType::Completed
                    | EventType::Incomplete,
                )
                | None => {}
            }
            if let Some(started) = websocket_started.take() {
                *started = true;
                self.emit_start(processor.output);
            }
            if matches!(
                event_type,
                Some(EventType::Done | EventType::Completed | EventType::Incomplete)
            ) {
                // Unknown statuses are absent on this backend. Record end_turn
                // even if the terminal frame fails finalization.
                if let Some(JsonValue::Object(response)) = event.get_mut("response") {
                    if let Some(end_turn) = response.get("end_turn").and_then(JsonValue::as_bool) {
                        processor.output.end_turn = Some(end_turn);
                    }
                    if !response
                        .get("status")
                        .and_then(JsonValue::as_str)
                        .is_some_and(|status| CODEX_RESPONSE_STATUSES.contains(&status))
                    {
                        response.shift_remove("status");
                    }
                }
                processor.handle_event(Some(EventType::Completed), &event)?;
                break;
            }
            processor.handle_event(event_type, &event)?;
        }
        processor.finish()
    }
}

// ---------------------------------------------------------------------------
// SSE parsing
// ---------------------------------------------------------------------------

/// TS `parseSSE`: `data:` frames of the response body as JSON values.
/// Dropping the stream cancels the body.
pub(crate) fn parse_sse(
    body: impl Stream<Item = Result<Bytes, Thrown>> + Unpin + Send + 'static,
    signal: Option<AbortSignal>,
) -> EventSource {
    let state = FrameReader::new(body, signal);
    futures::stream::try_unfold(state, |mut state| async move {
        while let Some(frame) = state.next(sse_boundary, read_sse_chunk).await? {
            let mut data_lines = frame
                .split('\n')
                .filter_map(|line| line.strip_prefix("data:").map(js_trim));
            let Some(first) = data_lines.next() else {
                continue;
            };
            let joined;
            let data = if let Some(second) = data_lines.next() {
                joined = join_with("\n", [first, second].into_iter().chain(data_lines));
                js_trim(&joined)
            } else {
                first
            };
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            let event = serde_json::from_str::<JsonValue>(data).map_err(|cause| {
                codex_protocol_error(format!("Invalid Codex SSE JSON: {cause}"))
            })?;
            return Ok(Some((event, state)));
        }
        Ok(None)
    })
    .boxed()
}

fn sse_boundary(buffer: &str, searched: usize) -> Option<std::ops::Range<usize>> {
    // Only the last LF could begin a delimiter across chunks.
    let search = searched.saturating_sub(1);
    let start = search
        + buffer.as_bytes()[search..]
            .windows(2)
            .position(|pair| pair == b"\n\n")?;
    Some(start..start + 2)
}

async fn read_sse_chunk(
    body: &mut (impl Stream<Item = Result<Bytes, Thrown>> + Unpin),
    signal: Option<&AbortSignal>,
) -> Result<Option<Bytes>, Thrown> {
    let Some(signal) = signal else {
        return body.next().await.transpose();
    };
    if signal.aborted() {
        return Err(aborted_error());
    }
    let aborted = registered_abort(signal);
    let next = tokio::select! {
        () = aborted => return Err(aborted_error()),
        next = body.next() => next,
    };
    if signal.aborted() {
        return Err(aborted_error());
    }
    next.transpose()
}
