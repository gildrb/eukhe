use std::fmt;
use std::future::Future;
use std::sync::Arc;

use eukhe_chord::context::AbortSignal;
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

pub use eukhe_types::pi_ai::*;

use crate::utils::diagnostics::Thrown;
use crate::utils::event_stream::AssistantMessageEventStream;
use crate::utils::stream_idle::StreamClock;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AttributeValue {
  String(String),
  Number(#[serde(serialize_with = "js_number::serialize")] f64),
  Bool(bool),
  Strings(Vec<String>),
  Numbers(Vec<f64>),
  Bools(Vec<bool>),
}

pub type SpanAttributes = IndexMap<String, AttributeValue>;

#[derive(Debug, Clone, PartialEq)]
pub struct SpanOptions {
  pub name: String,
  pub attributes: Option<SpanAttributes>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpanError {
  pub name: String,
  pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpanStatus {
  Ok,
  Error { error: Option<SpanError> },
}

pub type SpanCallback = Box<dyn FnOnce(Arc<dyn TelemetrySpan>) -> BoxFuture<'static, ()> + Send>;

pub trait TelemetryContext: Send + Sync {
  fn start_span(&self, options: SpanOptions, callback: SpanCallback) -> BoxFuture<'static, ()>;
}

pub trait TelemetrySpan: TelemetryContext {
  fn add_event(&self, name: &str, attributes: Option<SpanAttributes>);
  fn set_attributes(&self, attributes: SpanAttributes);
  fn set_status(&self, status: SpanStatus);
}

/// # Errors
pub async fn start_span<T, F, Fut>(
  context: &dyn TelemetryContext,
  options: SpanOptions,
  callback: F,
) -> Result<T, SpanCallbackDropped>
where
  T: Send + 'static,
  F: FnOnce(Arc<dyn TelemetrySpan>) -> Fut + Send + 'static,
  Fut: Future<Output = T> + Send + 'static,
{
  let (sender, receiver) = tokio::sync::oneshot::channel();
  context
    .start_span(
      options,
      Box::new(move |span| {
        Box::pin(async move {
          let _ = sender.send(callback(span).await);
        })
      }),
    )
    .await;
  receiver.await.map_err(|_| SpanCallbackDropped)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("telemetry span callback did not complete")]
pub struct SpanCallbackDropped;

pub type FetchFunction = Arc<
  dyn Fn(reqwest::Request) -> BoxFuture<'static, Result<reqwest::Response, Thrown>> + Send + Sync,
>;

pub type OnPayload<M> = Arc<
  dyn for<'a> Fn(JsonValue, &'a M) -> BoxFuture<'a, Result<Option<JsonValue>, Thrown>>
    + Send
    + Sync,
>;

pub type OnResponse<M> =
  Arc<dyn for<'a> Fn(ProviderResponse, &'a M) -> BoxFuture<'a, Result<(), Thrown>> + Send + Sync>;

pub type OnProviderStreamEvent =
  Arc<dyn for<'a> Fn(&'a JsonValue, &'a Model) -> BoxFuture<'a, Result<(), Thrown>> + Send + Sync>;

#[derive(Clone, Default, PartialEq, Eq)]
pub enum RequestAccount {
  #[default]
  Untracked,
  Explicit,
  Stored(Arc<str>),
}

impl fmt::Debug for RequestAccount {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(match self {
      Self::Untracked => "Untracked",
      Self::Explicit => "Explicit",
      Self::Stored(_) => "Stored(<redacted>)",
    })
  }
}

pub struct ProviderRequestOptions<M = Model> {
  pub signal: Option<AbortSignal>,
  pub telemetry_context: Option<Arc<dyn TelemetryContext>>,
  pub api_key: Option<String>,
  pub account: RequestAccount,
  pub fetch: Option<FetchFunction>,
  pub env: Option<ProviderEnv>,
  pub on_payload: Option<OnPayload<M>>,
  pub on_response: Option<OnResponse<M>>,
  pub headers: Option<ProviderHeaders>,
  pub timeout_ms: Option<f64>,
  pub max_retries: Option<u32>,
  pub max_retry_delay_ms: Option<f64>,
  pub stream_idle_timeout_ms: Option<f64>,
  pub stream_clock: Option<StreamClock>,
  pub stream_repeat_limit: Option<u32>,
}

impl<M> Default for ProviderRequestOptions<M> {
  fn default() -> Self {
    Self {
      signal: None,
      telemetry_context: None,
      api_key: None,
      account: RequestAccount::Untracked,
      fetch: None,
      env: None,
      on_payload: None,
      on_response: None,
      headers: None,
      timeout_ms: None,
      max_retries: None,
      max_retry_delay_ms: None,
      stream_idle_timeout_ms: None,
      stream_clock: None,
      stream_repeat_limit: None,
    }
  }
}

impl<M> Clone for ProviderRequestOptions<M> {
  fn clone(&self) -> Self {
    Self {
      signal: self.signal.clone(),
      telemetry_context: self.telemetry_context.clone(),
      api_key: self.api_key.clone(),
      account: self.account.clone(),
      fetch: self.fetch.clone(),
      env: self.env.clone(),
      on_payload: self.on_payload.clone(),
      on_response: self.on_response.clone(),
      headers: self.headers.clone(),
      timeout_ms: self.timeout_ms,
      max_retries: self.max_retries,
      max_retry_delay_ms: self.max_retry_delay_ms,
      stream_idle_timeout_ms: self.stream_idle_timeout_ms,
      stream_clock: self.stream_clock.clone(),
      stream_repeat_limit: self.stream_repeat_limit,
    }
  }
}

impl<M> fmt::Debug for ProviderRequestOptions<M> {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("ProviderRequestOptions")
      .field("signal", &self.signal)
      .field(
        "telemetry_context",
        &self.telemetry_context.as_ref().map(|_| "TelemetryContext"),
      )
      .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
      .field("account", &self.account)
      .field("fetch", &self.fetch.as_ref().map(|_| "FetchFunction"))
      .field("env", &self.env)
      .field("on_payload", &self.on_payload.as_ref().map(|_| "OnPayload"))
      .field(
        "on_response",
        &self.on_response.as_ref().map(|_| "OnResponse"),
      )
      .field("headers", &self.headers)
      .field("timeout_ms", &self.timeout_ms)
      .field("max_retries", &self.max_retries)
      .field("max_retry_delay_ms", &self.max_retry_delay_ms)
      .field("stream_idle_timeout_ms", &self.stream_idle_timeout_ms)
      .field("stream_clock", &self.stream_clock)
      .field("stream_repeat_limit", &self.stream_repeat_limit)
      .finish()
  }
}

#[derive(Clone, Default)]
pub struct StreamOptions {
  pub request: ProviderRequestOptions<Model>,
  pub on_provider_stream_event: Option<OnProviderStreamEvent>,
  pub temperature: Option<f64>,
  pub sampling_params: Option<SamplingParams>,
  pub max_tokens: Option<u64>,
  pub transport: Option<Transport>,
  pub cache_retention: Option<CacheRetention>,
  pub system_cache_breakpoint: Option<String>,
  pub session_id: Option<String>,
  pub websocket_connect_timeout_ms: Option<f64>,
  pub metadata: Option<JsonObject>,
  pub service_tier: Option<ServiceTier>,
}

impl fmt::Debug for StreamOptions {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("StreamOptions")
      .field("request", &self.request)
      .field(
        "on_provider_stream_event",
        &self
          .on_provider_stream_event
          .as_ref()
          .map(|_| "OnProviderStreamEvent"),
      )
      .field("temperature", &self.temperature)
      .field("sampling_params", &self.sampling_params)
      .field("max_tokens", &self.max_tokens)
      .field("transport", &self.transport)
      .field("cache_retention", &self.cache_retention)
      .field("system_cache_breakpoint", &self.system_cache_breakpoint)
      .field("session_id", &self.session_id)
      .field(
        "websocket_connect_timeout_ms",
        &self.websocket_connect_timeout_ms,
      )
      .field("metadata", &self.metadata)
      .field("service_tier", &self.service_tier)
      .finish()
  }
}

#[derive(Debug, Clone, Default)]
pub struct ProviderStreamOptions {
  pub stream: StreamOptions,
  pub extra: JsonObject,
}

#[derive(Debug, Clone, Default)]
pub struct DeferredFetchOptions {
  pub request: ProviderRequestOptions<Model>,
  pub wait: Option<f64>,
}

pub type DeferredCancelOptions = ProviderRequestOptions<Model>;

#[derive(Debug, Clone, Default)]
pub struct ClassifierOptions {
  pub request: ProviderRequestOptions<ClassifierModel>,
  pub temperature: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct ImagesOptions {
  pub request: ProviderRequestOptions<ImageModel>,
  pub metadata: Option<JsonObject>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeferredWindow {
  #[serde(rename = "15m")]
  Minutes15,
  #[serde(rename = "1h")]
  Hours1,
  #[serde(rename = "24h")]
  Hours24,
}

impl DeferredWindow {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Minutes15 => "15m",
      Self::Hours1 => "1h",
      Self::Hours24 => "24h",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeferredRequest {
  Flag(bool),
  Window(Option<DeferredWindow>),
}

#[derive(Debug, Clone, Default)]
pub struct SimpleStreamOptions {
  pub stream: StreamOptions,
  pub tool_choice: Option<ToolChoice>,
  pub reasoning: Option<ThinkingLevel>,
  pub disable_reasoning: bool,
  pub deferred: Option<DeferredRequest>,
  pub thinking_budgets: Option<ThinkingBudgets>,
}

pub type StreamFunction<O = StreamOptions> =
  Arc<dyn Fn(&Model, TranscriptContext, Option<O>) -> AssistantMessageEventStream + Send + Sync>;

pub type ImagesFunction<O = ImagesOptions> = Arc<
  dyn Fn(&ImageModel, ImagesContext, Option<O>) -> BoxFuture<'static, Result<AssistantImages, Thrown>>
    + Send
    + Sync,
>;

pub type ClassifierFunction<O = ClassifierOptions> = Arc<
  dyn Fn(
      &ClassifierModel,
      ClassifierContext,
      Option<O>,
    ) -> BoxFuture<'static, Result<ClassifierResult, Thrown>>
    + Send
    + Sync,
>;
