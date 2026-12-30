#![allow(dead_code)] // Each test binary uses a subset.

pub mod azure;

use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::types::{AssistantMessage, AssistantMessageEvent, FetchFunction, JsonValue};
use eukhe_ai::utils::event_stream::AssistantMessageEventStream;
use futures::StreamExt;

#[derive(Debug, Clone)]
pub struct CapturedRequest {
  pub url: String,
  pub headers: reqwest::header::HeaderMap,
  pub body: JsonValue,
}

impl CapturedRequest {
  pub fn header(&self, name: &str) -> Option<String> {
    self
      .headers
      .get(name)
      .and_then(|value| value.to_str().ok())
      .map(str::to_owned)
  }
}

#[derive(Debug, Clone)]
pub struct MockResponse {
  pub status: u16,
  pub content_type: String,
  pub body: String,
}

impl MockResponse {
  pub fn sse(body: impl Into<String>) -> Self {
    Self {
      status: 200,
      content_type: "text/event-stream".to_owned(),
      body: body.into(),
    }
  }

  pub fn json(status: u16, body: impl Into<String>) -> Self {
    Self {
      status,
      content_type: "application/json".to_owned(),
      body: body.into(),
    }
  }
}

pub fn sse_events(events: &[JsonValue]) -> String {
  events.iter().fold(String::new(), |mut body, event| {
    use std::fmt::Write as _;
    let _ = write!(body, "data: {event}\n\n");
    body
  })
}

pub fn mock_fetch(
  responses: Vec<MockResponse>,
) -> (FetchFunction, Arc<Mutex<Vec<CapturedRequest>>>) {
  let captured: Arc<Mutex<Vec<CapturedRequest>>> = Arc::default();
  let sink = Arc::clone(&captured);
  let fetch: FetchFunction = Arc::new(move |request: reqwest::Request| {
    let body = request
      .body()
      .and_then(reqwest::Body::as_bytes)
      .map_or(JsonValue::Null, |bytes| {
        serde_json::from_slice(bytes).unwrap_or(JsonValue::Null)
      });
    let mut requests = sink.lock().unwrap_or_else(PoisonError::into_inner);
    let index = requests.len();
    requests.push(CapturedRequest {
      url: request.url().to_string(),
      headers: request.headers().clone(),
      body,
    });
    drop(requests);
    let response = responses
      .get(index)
      .or_else(|| responses.last())
      .cloned()
      .expect("at least one mock response");
    Box::pin(async move {
      let http = http::Response::builder()
        .status(response.status)
        .header("content-type", response.content_type)
        .body(response.body)
        .expect("mock response");
      Ok(reqwest::Response::from(http))
    })
  });
  (fetch, captured)
}

pub async fn collect(
  stream: AssistantMessageEventStream,
) -> (Vec<AssistantMessageEvent>, AssistantMessage) {
  let events: Vec<AssistantMessageEvent> = stream.events().collect().await;
  let result = stream.result().await;
  (events, result)
}
