#![allow(dead_code)] // Each test binary uses a subset.

use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::types::{AssistantMessage, AssistantMessageEvent, FetchFunction, JsonValue};
use eukhe_ai::utils::event_stream::AssistantMessageEventStream;
use eukhe_types::pi_ai::Model;
use futures::StreamExt;
use serde_json::json;

#[derive(Debug, Clone)]
pub struct CapturedRequest {
  pub url: String,
  pub headers: reqwest::header::HeaderMap,
  pub body: JsonValue,
}

impl CapturedRequest {
  #[must_use]
  pub fn header(&self, name: &str) -> Option<String> {
    self
      .headers
      .get(name)
      .and_then(|value| value.to_str().ok())
      .map(str::to_owned)
  }

  #[must_use]
  pub fn path(&self) -> String {
    reqwest::Url::parse(&self.url).map_or_default(|url| url.path().to_owned())
  }
}

#[derive(Debug, Clone)]
pub struct MockResponse {
  pub status: u16,
  pub headers: Vec<(String, String)>,
  pub body: String,
}

impl MockResponse {
  #[must_use]
  pub fn sse(body: impl Into<String>) -> Self {
    Self {
      status: 200,
      headers: vec![("content-type".into(), "text/event-stream".into())],
      body: body.into(),
    }
  }

  #[must_use]
  pub fn json(status: u16, body: impl Into<String>) -> Self {
    Self {
      status,
      headers: vec![("content-type".into(), "application/json".into())],
      body: body.into(),
    }
  }

  #[must_use]
  pub fn with_header(mut self, name: &str, value: &str) -> Self {
    self.headers.push((name.into(), value.into()));
    self
  }
}

#[must_use]
pub fn sse_body(events: &[(&str, JsonValue)]) -> String {
  events
    .iter()
    .map(|(event, data)| {
      let data = match data {
        JsonValue::String(text) => text.clone(),
        other => other.to_string(),
      };
      format!("event: {event}\ndata: {data}\n")
    })
    .collect::<Vec<_>>()
    .join("\n")
}

#[must_use]
pub fn sse_of(events: &[JsonValue]) -> String {
  let named: Vec<(&str, JsonValue)> = events
    .iter()
    .map(|event| {
      (
        event.get("type").and_then(JsonValue::as_str).unwrap_or(""),
        event.clone(),
      )
    })
    .collect();
  sse_body(&named)
}

#[must_use]
pub fn text_response_events(text: &str) -> Vec<JsonValue> {
  vec![
    json!({"type": "message_start", "message": {"id": "msg_test", "usage": {"input_tokens": 12, "output_tokens": 0, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}}}),
    json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
    json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
    json!({"type": "content_block_stop", "index": 0}),
    json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"input_tokens": 12, "output_tokens": 5, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0}}),
    json!({"type": "message_stop"}),
  ]
}

pub type Captured = Arc<Mutex<Vec<CapturedRequest>>>;

#[must_use]
pub fn requests(captured: &Captured) -> Vec<CapturedRequest> {
  captured
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .clone()
}

pub fn mock_fetch_with(
  respond: impl Fn(&CapturedRequest) -> MockResponse + Send + Sync + 'static,
) -> (FetchFunction, Captured) {
  let captured: Captured = Arc::default();
  let sink = Arc::clone(&captured);
  let respond = Arc::new(respond);
  let fetch: FetchFunction = Arc::new(move |request: reqwest::Request| {
    let body = request
      .body()
      .and_then(reqwest::Body::as_bytes)
      .map_or(JsonValue::Null, |bytes| {
        serde_json::from_slice(bytes).unwrap_or(JsonValue::Null)
      });
    let captured_request = CapturedRequest {
      url: request.url().to_string(),
      headers: request.headers().clone(),
      body,
    };
    let response = respond(&captured_request);
    sink
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push(captured_request);
    Box::pin(async move {
      let mut builder = http::Response::builder().status(response.status);
      for (name, value) in &response.headers {
        builder = builder.header(name, value);
      }
      let http = builder.body(response.body).expect("mock response");
      Ok(reqwest::Response::from(http))
    })
  });
  (fetch, captured)
}

#[must_use]
pub fn mock_fetch(response: MockResponse) -> (FetchFunction, Captured) {
  mock_fetch_with(move |_| response.clone())
}

#[must_use]
pub fn ok_fetch() -> (FetchFunction, Captured) {
  mock_fetch(MockResponse::sse(sse_of(&text_response_events("Hello"))))
}

pub async fn collect(
  stream: AssistantMessageEventStream,
) -> (Vec<AssistantMessageEvent>, AssistantMessage) {
  let events: Vec<AssistantMessageEvent> = stream.events().collect().await;
  let result = stream.result().await;
  (events, result)
}

#[must_use]
pub fn model(overrides: &JsonValue) -> Model {
  let mut base = json!({
      "id": "claude-test",
      "name": "Claude Test",
      "api": "anthropic-messages",
      "provider": "anthropic",
      "baseUrl": "https://api.anthropic.com",
      "reasoning": false,
      "input": ["text"],
      "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0},
      "contextWindow": 100_000,
      "maxTokens": 4096,
  });
  if let (Some(base), Some(overrides)) = (base.as_object_mut(), overrides.as_object()) {
    for (key, value) in overrides {
      base.insert(key.clone(), value.clone());
    }
  }
  serde_json::from_value(base).expect("model")
}

#[must_use]
pub fn context(value: &JsonValue) -> eukhe_types::pi_ai::TranscriptContext {
  let context: eukhe_types::pi_ai::Context =
    serde_json::from_value(value.clone()).expect("context");
  eukhe_ai::utils::transcript::normalize_context(context)
}

#[must_use]
pub fn minimal_sse() -> MockResponse {
  MockResponse::sse(sse_of(&[
    json!({"type": "message_start", "message": {"id": "msg_test", "usage": {"input_tokens": 1, "output_tokens": 0}}}),
    json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 1}}),
    json!({"type": "message_stop"}),
  ]))
}

#[must_use]
pub fn federation_fetch() -> (FetchFunction, Captured) {
  mock_fetch_with(|request| {
    if request.path() == "/v1/oauth/token" {
      MockResponse::json(
        200,
        r#"{"access_token":"federated-token","expires_in":3600}"#,
      )
    } else {
      minimal_sse()
    }
  })
}

#[must_use]
pub fn builtin_model(provider: &str, id: &str, overrides: &JsonValue) -> Model {
  let model = eukhe_ai::providers::all::get_builtin_model(provider, id)
    .unwrap_or_else(|| panic!("built-in model {provider}/{id}"));
  let mut value = serde_json::to_value(model).expect("model json");
  if let (Some(base), Some(overrides)) = (value.as_object_mut(), overrides.as_object()) {
    for (key, value) in overrides {
      base.insert(key.clone(), value.clone());
    }
  }
  serde_json::from_value(value).expect("model")
}

pub type CapturedPayload = Arc<Mutex<Option<JsonValue>>>;

#[must_use]
pub fn capturing_on_payload() -> (eukhe_ai::types::OnPayload<Model>, CapturedPayload) {
  let captured: CapturedPayload = Arc::default();
  let sink = Arc::clone(&captured);
  let on_payload: eukhe_ai::types::OnPayload<Model> = Arc::new(move |payload, _model| {
    *sink.lock().unwrap_or_else(PoisonError::into_inner) = Some(payload);
    Box::pin(async {
      Err(
        eukhe_ai::utils::diagnostics::ErrorObject::named("PayloadCaptured", "payload captured")
          .thrown(),
      )
    })
  });
  (on_payload, captured)
}

#[must_use]
pub fn take_payload(captured: &CapturedPayload) -> JsonValue {
  captured
    .lock()
    .unwrap_or_else(PoisonError::into_inner)
    .take()
    .expect("Expected payload to be captured before request failure")
}

pub async fn capture_simple_payload(
  model: &Model,
  options: eukhe_ai::types::SimpleStreamOptions,
) -> JsonValue {
  let mut model = model.clone();
  "http://127.0.0.1:9".clone_into(&mut model.base_url);
  let (on_payload, captured) = capturing_on_payload();
  let mut options = options;
  options.stream.request.api_key = Some("fake-key".into());
  options.stream.request.on_payload = Some(on_payload);
  let context: eukhe_types::pi_ai::Context = serde_json::from_value(json!({
      "messages": [{ "role": "user", "content": "Hello", "timestamp": 1 }],
  }))
  .expect("context");
  let context = eukhe_ai::utils::transcript::normalize_context(context);
  let _ = eukhe_ai::api::anthropic_messages::stream_simple(&model, &context, &options)
    .result()
    .await;
  take_payload(&captured)
}

pub fn assert_match_object(actual: &JsonValue, expected: &JsonValue) {
  assert!(
    matches_object(actual, expected),
    "expected {actual} to match object {expected}"
  );
}

fn matches_object(actual: &JsonValue, expected: &JsonValue) -> bool {
  match (actual, expected) {
    (JsonValue::Object(actual), JsonValue::Object(expected)) => {
      expected.iter().all(|(key, value)| {
        actual
          .get(key)
          .is_some_and(|actual| matches_object(actual, value))
      })
    }
    (JsonValue::Array(actual), JsonValue::Array(expected)) => {
      actual.len() == expected.len()
        && actual
          .iter()
          .zip(expected)
          .all(|(actual, expected)| matches_object(actual, expected))
    }
    _ => actual == expected,
  }
}

#[must_use]
pub fn resolve_test_api_key(provider: &str) -> Option<String> {
  let name = format!(
    "PI_TEST_{}_TOKEN",
    provider.to_uppercase().replace('-', "_")
  );
  std::env::var(name).ok().filter(|value| !value.is_empty())
}
