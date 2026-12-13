//! The `@google/genai` streaming response path: `ApiClient.streamApiCall`
//! (the `fetch`, `throwErrorIfNotOK`), `processStreamResponse` (the SSE
//! decoder with its in-band error check), and the per-chunk
//! `generateContentResponseFromMldev` / `generateContentResponseFromVertex`
//! transforms.

#[cfg(test)]
use std::collections::VecDeque;
use std::future::Future;

use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::{JsonObject, JsonValue};
use reqwest::header::CONTENT_TYPE;
use serde_json::json;

use super::transform::{as_object, copy};
use crate::utils::diagnostics::{ErrorObject, Thrown};
use crate::utils::headers::headers_to_record;
use crate::utils::js::{js_trim, json_stringify};
use crate::utils::json_parse::json_parse;
use crate::utils::utf8_stream::Utf8StreamDecoder;

/// The `AbortError` a `fetch` rejects with when the SDK's per-attempt
/// controller aborts (it is aborted without a reason).
fn abort_error() -> Thrown {
    ErrorObject::named("AbortError", "This operation was aborted").thrown()
}

/// Node `fetch` network failure.
fn fetch_failed() -> Thrown {
    ErrorObject::named("TypeError", "fetch failed").thrown()
}

/// Node `fetch` body failure after the response started.
fn terminated() -> Thrown {
    ErrorObject::named("TypeError", "terminated").thrown()
}

/// SDK `ApiError`: `name` `ApiError` with a numeric `status`.
fn api_error(message: String, status: u16) -> Thrown {
    ErrorObject {
        status: Some(Some(JsonValue::from(status))),
        ..ErrorObject::named("ApiError", message)
    }
    .thrown()
}

fn parse_response(text: &str) -> Result<JsonValue, Thrown> {
    json_parse(text).map_err(|error| ErrorObject::named("SyntaxError", error.message).thrown())
}

/// Run `future` unless `signal` aborts first.
async fn abortable<T>(
    future: impl Future<Output = T>,
    signal: Option<&AbortSignal>,
) -> Result<T, Thrown> {
    match signal {
        Some(signal) => tokio::select! {
            biased;
            _ = signal.cancelled() => Err(abort_error()),
            value = future => Ok(value),
        },
        None => Ok(future.await),
    }
}

/// `apiClient.requestStream(...)`: POST the body and resolve with the event
/// stream once the response is OK.
pub(super) async fn stream_api_call(
    client: &reqwest::Client,
    url: url::Url,
    headers: Vec<(String, String)>,
    body: String,
    signal: Option<&AbortSignal>,
    vertexai: bool,
) -> Result<GenerateContentStream, Thrown> {
    if signal.is_some_and(AbortSignal::aborted) {
        return Err(abort_error());
    }
    let mut request = client.post(url);
    for (name, value) in &headers {
        request = request.header(name.as_str(), value.as_str());
    }
    let response = abortable(request.body(body).send(), signal)
        .await?
        .map_err(|_| fetch_failed())?;
    let response = throw_error_if_not_ok(response, signal).await?;
    let headers = headers_to_record(response.headers());
    Ok(GenerateContentStream {
        source: Source::Http(Box::new(HttpSource {
            sdk_http_response: json!({ "headers": headers }),
            response,
            signal: signal.cloned(),
            decoder: Utf8StreamDecoder::default(),
            buffer: String::new(),
            done: false,
        })),
        vertexai,
    })
}

/// `throwErrorIfNotOK(response)`.
async fn throw_error_if_not_ok(
    response: reqwest::Response,
    signal: Option<&AbortSignal>,
) -> Result<reqwest::Response, Thrown> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let is_json = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains("application/json"));
    // Node's `statusText` is the reason phrase; HTTP/2 has none.
    let status_text = if response.version() == reqwest::Version::HTTP_2 {
        ""
    } else {
        status.canonical_reason().unwrap_or_default()
    };
    let text = abortable(response.text(), signal)
        .await?
        .map_err(|_| terminated())?;
    let error_body = if is_json {
        parse_response(&text)?
    } else {
        json!({ "error": { "message": text, "code": status.as_u16(), "status": status_text } })
    };
    let message = json_stringify(&error_body);
    if (400..600).contains(&status.as_u16()) {
        return Err(api_error(message, status.as_u16()));
    }
    Err(ErrorObject::new(message).thrown())
}

struct HttpSource {
    response: reqwest::Response,
    sdk_http_response: JsonValue,
    signal: Option<AbortSignal>,
    /// The SDK's streaming `TextDecoder`.
    decoder: Utf8StreamDecoder,
    buffer: String,
    done: bool,
}

enum Source {
    Http(Box<HttpSource>),
    /// Canned chunks (the test mock of `generateContentStream`).
    #[cfg(test)]
    Chunks(VecDeque<JsonValue>),
}

/// The async iterable `generateContentStream` resolves with: yields one
/// `GenerateContentResponse` (as JSON) per server-sent event.
pub(crate) struct GenerateContentStream {
    source: Source,
    vertexai: bool,
}

const DATA_PREFIX: &str = "data:";
const DELIMITERS: [&str; 3] = ["\n\n", "\r\r", "\r\n\r\n"];

impl GenerateContentStream {
    #[cfg(test)]
    pub(crate) fn from_chunks(chunks: Vec<JsonValue>) -> Self {
        Self {
            source: Source::Chunks(chunks.into()),
            vertexai: false,
        }
    }

    /// The next response chunk; `None` at the end of the stream.
    pub(crate) async fn next(&mut self) -> Result<Option<JsonValue>, Thrown> {
        let vertexai = self.vertexai;
        match &mut self.source {
            Source::Http(source) => {
                if source.done {
                    return Ok(None);
                }
                let event = source.next_event().await;
                source.done = !matches!(event, Ok(Some(_)));
                let Some(text) = event? else {
                    return Ok(None);
                };
                // `chunk.json()`.
                let parsed = parse_response(&text)?;
                let mut response = if vertexai {
                    generate_content_response_from_vertex(&parsed)
                } else {
                    generate_content_response_from_mldev(&parsed)
                };
                response.insert("sdkHttpResponse".into(), source.sdk_http_response.clone());
                Ok(Some(JsonValue::Object(response)))
            }
            #[cfg(test)]
            Source::Chunks(chunks) => Ok(chunks.pop_front()),
        }
    }
}

impl HttpSource {
    /// Drain complete events before reading (or checking cancellation)
    /// again, including when one chunk contained several events.
    async fn next_event(&mut self) -> Result<Option<String>, Thrown> {
        loop {
            if let Some(event) = self.buffered_event() {
                return Ok(Some(event));
            }
            let chunk = abortable(self.response.chunk(), self.signal.as_ref())
                .await?
                .map_err(|_| terminated())?;
            let Some(bytes) = chunk else {
                // The SDK never flushes its streaming decoder: undecoded
                // trailing bytes are dropped.
                if !js_trim(&self.buffer).is_empty() {
                    return Err(ErrorObject::new("Incomplete JSON segment at the end").thrown());
                }
                return Ok(None);
            };
            let chunk_string = self.decoder.decode(&bytes);
            if let Some(error) = chunk_error(&chunk_string) {
                return Err(error);
            }
            self.buffer.push_str(&chunk_string);
        }
    }

    /// Consume non-data segments and return the next complete payload.
    fn buffered_event(&mut self) -> Option<String> {
        loop {
            let (index, length) = DELIMITERS
                .iter()
                .filter_map(|delimiter| {
                    self.buffer
                        .find(delimiter)
                        .map(|index| (index, delimiter.len()))
                })
                .min_by_key(|(index, _)| *index)?;
            let data = js_trim(&self.buffer[..index])
                .strip_prefix(DATA_PREFIX)
                .map(js_trim)
                .map(str::to_owned);
            self.buffer.drain(..index + length);
            if data.is_some() {
                return data;
            }
        }
    }
}

/// A whole chunk can be a JSON API error rather than an SSE fragment.
fn chunk_error(chunk: &str) -> Option<Thrown> {
    let parsed = json_parse(chunk).ok()?;
    let error = parsed.get("error")?;
    let code = error
        .get("code")?
        .as_f64()
        .filter(|code| (400.0..600.0).contains(code))?;
    let status = error
        .get("status")
        .map_or_else(|| "undefined".to_owned(), crate::utils::js::js_to_string);
    let message = format!("got status: {status}. {}", json_stringify(&parsed));
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    // `code` is within 400..600.
    let code = code as u16;
    Some(api_error(message, code))
}

/// `candidateFromMldev`.
fn candidate_from_mldev(candidate: &JsonValue) -> JsonValue {
    let from = as_object(candidate);
    let mut to = JsonObject::new();
    copy(&from, &mut to, "content");
    if let Some(citation) = from
        .get("citationMetadata")
        .filter(|value| !value.is_null())
    {
        let mut citations = JsonObject::new();
        if let Some(sources) = citation
            .get("citationSources")
            .filter(|value| !value.is_null())
        {
            citations.insert("citations".into(), sources.clone());
        }
        to.insert("citationMetadata".into(), JsonValue::Object(citations));
    }
    for key in [
        "tokenCount",
        "finishReason",
        "groundingMetadata",
        "avgLogprobs",
        "index",
        "logprobsResult",
        "safetyRatings",
        "urlContextMetadata",
    ] {
        copy(&from, &mut to, key);
    }
    JsonValue::Object(to)
}

/// `generateContentResponseFromMldev`.
fn generate_content_response_from_mldev(response: &JsonValue) -> JsonObject {
    let from = as_object(response);
    let mut to = JsonObject::new();
    copy(&from, &mut to, "sdkHttpResponse");
    if let Some(candidates) = from.get("candidates").filter(|value| !value.is_null()) {
        let candidates = match candidates {
            JsonValue::Array(items) => {
                JsonValue::Array(items.iter().map(candidate_from_mldev).collect())
            }
            other => other.clone(),
        };
        to.insert("candidates".into(), candidates);
    }
    for key in [
        "modelVersion",
        "promptFeedback",
        "responseId",
        "usageMetadata",
        "modelStatus",
    ] {
        copy(&from, &mut to, key);
    }
    to
}

/// `generateContentResponseFromVertex`.
fn generate_content_response_from_vertex(response: &JsonValue) -> JsonObject {
    let from = as_object(response);
    let mut to = JsonObject::new();
    for key in [
        "sdkHttpResponse",
        "candidates",
        "createTime",
        "modelVersion",
        "promptFeedback",
        "responseId",
        "usageMetadata",
    ] {
        copy(&from, &mut to, key);
    }
    to
}
