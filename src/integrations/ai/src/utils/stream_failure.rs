use eukhe_chord::json::utf16_prefix;
use eukhe_types::pi_ai::{
  AssistantMessage, AssistantMessageDiagnostic, DiagnosticCode, DiagnosticErrorInfo,
  DiagnosticKind, JsonValue, StopReason, StreamFailureKind,
};
use serde::{Deserialize, Serialize};

use eukhe_bend::rules::stream_failure as rules;

use crate::utils::diagnostics::append_assistant_message_diagnostic;
use crate::utils::js::utf16_len;
use crate::utils::now_ms;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepeatedLines {
  pub period: u32,
  pub line: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StreamFailureInfo {
  pub kind: StreamFailureKind,
  #[serde(
    rename = "providerErrorType",
    default,
    skip_serializing_if = "Option::is_none"
  )]
  pub provider_error_type: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub status: Option<u16>,
  #[serde(rename = "requestId", default, skip_serializing_if = "Option::is_none")]
  pub request_id: Option<String>,
  #[serde(
    rename = "retryAfterMs",
    default,
    skip_serializing_if = "Option::is_none"
  )]
  pub retry_after_ms: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub raw: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub repeated: Option<RepeatedLines>,
  #[serde(
    rename = "idleTimeoutMs",
    default,
    skip_serializing_if = "Option::is_none"
  )]
  pub idle_timeout_ms: Option<u64>,
}

impl StreamFailureInfo {
  #[must_use]
  pub fn unknown() -> Self {
    Self {
      kind: StreamFailureKind::Unknown,
      provider_error_type: None,
      status: None,
      request_id: None,
      retry_after_ms: None,
      raw: None,
      repeated: None,
      idle_timeout_ms: None,
    }
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StreamFailureError {
  pub message: String,
  pub info: StreamFailureInfo,
}

impl std::fmt::Display for StreamFailureError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for StreamFailureError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionErrorKind {
  Connect,
  Timeout,
  Reset,
  H2Request(H2Failure),
  H2MidStream(H2Failure),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum H2Failure {
  StreamReset { nghttp2_code: String },
  SessionClosed { code: u32 },
  Canceled,
  Protocol,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionErrorProfile {
  Sdk,
  RawFetch,
  MistralSdk,
  AwsHttp1 { host: String, port: u16 },
  AwsHttp2 { host: String, port: u16 },
}

pub const AWS_DESERIALIZATION_HINT: &str =
    "\n  Deserialization error: to see the raw response, inspect the hidden field {error}.$response on this object.";

#[must_use]
pub fn h2_failure_text(failure: &H2Failure) -> String {
  match failure {
    H2Failure::StreamReset { nghttp2_code } => {
      format!("Stream closed with error code {nghttp2_code}")
    }
    H2Failure::SessionClosed { code } => format!("Session closed with error code {code}"),
    H2Failure::Canceled => "The pending stream has been canceled".to_string(),
    H2Failure::Protocol => "Protocol error".to_string(),
  }
}

#[must_use]
pub fn h2_failure_message(failure: &H2Failure, mid_stream: bool) -> String {
  let mut message = h2_failure_text(failure);
  if mid_stream {
    message.push_str(AWS_DESERIALIZATION_HINT);
  }
  message
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProviderHttpError {
  pub message: String,
  pub status: Option<u16>,
  pub body: Option<String>,
  pub headers: std::collections::HashMap<String, String>,
  pub request_id: Option<String>,
  pub sdk_name: Option<String>,
  pub retry_after_ms: Option<u64>,
  pub provider_error_type: Option<String>,
}

impl std::fmt::Display for ProviderHttpError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for ProviderHttpError {}

#[derive(Debug, Clone, PartialEq)]
pub struct ProviderConnectionError {
  pub kind: ConnectionErrorKind,
  pub profile: ConnectionErrorProfile,
  pub cause: String,
}

pub const RUNTIME_CONNECT_REFUSED_MESSAGE: &str =
  "Unable to connect. Is the computer able to access the url?";

impl ProviderConnectionError {
  #[must_use]
  pub fn message(&self) -> String {
    match (&self.profile, &self.kind) {
      (
        ConnectionErrorProfile::Sdk,
        ConnectionErrorKind::Connect
        | ConnectionErrorKind::Reset
        | ConnectionErrorKind::H2Request(_)
        | ConnectionErrorKind::H2MidStream(_),
      ) => "Connection error.".to_string(),
      (
        ConnectionErrorProfile::Sdk
        | ConnectionErrorProfile::AwsHttp1 { .. }
        | ConnectionErrorProfile::AwsHttp2 { .. },
        ConnectionErrorKind::Timeout,
      ) => "Request timed out.".to_string(),
      (
        ConnectionErrorProfile::RawFetch,
        ConnectionErrorKind::Connect
        | ConnectionErrorKind::Reset
        | ConnectionErrorKind::H2Request(_)
        | ConnectionErrorKind::H2MidStream(_),
      ) => RUNTIME_CONNECT_REFUSED_MESSAGE.to_string(),
      (
        ConnectionErrorProfile::RawFetch | ConnectionErrorProfile::MistralSdk,
        ConnectionErrorKind::Timeout,
      ) => {
        format!("Request timed out: {}", self.cause)
      }
      (
        ConnectionErrorProfile::MistralSdk,
        ConnectionErrorKind::Connect
        | ConnectionErrorKind::Reset
        | ConnectionErrorKind::H2Request(_)
        | ConnectionErrorKind::H2MidStream(_),
      ) => format!("Unexpected HTTP client error: TypeError: {RUNTIME_CONNECT_REFUSED_MESSAGE}"),
      (ConnectionErrorProfile::AwsHttp1 { host, port }, ConnectionErrorKind::Connect) => {
        format!("connect ECONNREFUSED {host}:{port}")
      }
      (
        ConnectionErrorProfile::AwsHttp1 { .. },
        ConnectionErrorKind::Reset
        | ConnectionErrorKind::H2Request(_)
        | ConnectionErrorKind::H2MidStream(_),
      ) => "read ECONNRESET".to_string(),
      (ConnectionErrorProfile::AwsHttp2 { host, port }, ConnectionErrorKind::Connect) => {
        format!(
          "The pending stream has been canceled (caused by: connect ECONNREFUSED {host}:{port})"
        )
      }
      (ConnectionErrorProfile::AwsHttp2 { .. }, ConnectionErrorKind::Reset) => {
        "Protocol error".to_string()
      }
      (ConnectionErrorProfile::AwsHttp2 { .. }, ConnectionErrorKind::H2Request(failure)) => {
        h2_failure_message(failure, false)
      }
      (ConnectionErrorProfile::AwsHttp2 { .. }, ConnectionErrorKind::H2MidStream(failure)) => {
        h2_failure_message(failure, true)
      }
    }
  }

  #[must_use]
  pub fn error_name(&self) -> &'static str {
    if matches!(self.profile, ConnectionErrorProfile::RawFetch) {
      return "TypeError";
    }
    if matches!(self.profile, ConnectionErrorProfile::MistralSdk) {
      return "UnexpectedClientError";
    }
    if matches!(self.profile, ConnectionErrorProfile::AwsHttp1 { .. })
      && matches!(self.kind, ConnectionErrorKind::Reset)
    {
      return "TimeoutError";
    }
    "Error"
  }

  #[must_use]
  pub fn error_code(&self) -> Option<&'static str> {
    match (&self.profile, &self.kind) {
      (ConnectionErrorProfile::RawFetch, _) => Some("ConnectionRefused"),
      (ConnectionErrorProfile::MistralSdk, _) => Some("UnexpectedClientError"),
      (ConnectionErrorProfile::AwsHttp1 { .. }, ConnectionErrorKind::Connect) => {
        Some("ECONNREFUSED")
      }
      (ConnectionErrorProfile::AwsHttp1 { .. }, ConnectionErrorKind::Reset) => Some("ECONNRESET"),
      (ConnectionErrorProfile::Sdk, _)
      | (
        ConnectionErrorProfile::AwsHttp1 { .. },
        ConnectionErrorKind::Timeout
        | ConnectionErrorKind::H2Request(_)
        | ConnectionErrorKind::H2MidStream(_),
      )
      | (ConnectionErrorProfile::AwsHttp2 { .. }, ConnectionErrorKind::Timeout) => None,
      (ConnectionErrorProfile::AwsHttp2 { .. }, ConnectionErrorKind::Connect) => {
        Some("ERR_HTTP2_STREAM_CANCEL")
      }
      (ConnectionErrorProfile::AwsHttp2 { .. }, ConnectionErrorKind::Reset) => {
        Some("ERR_HTTP2_ERROR")
      }
      (
        ConnectionErrorProfile::AwsHttp2 { .. },
        ConnectionErrorKind::H2Request(ref failure) | ConnectionErrorKind::H2MidStream(ref failure),
      ) => match failure {
        H2Failure::StreamReset { .. } => Some("ERR_HTTP2_STREAM_ERROR"),
        H2Failure::SessionClosed { .. } => Some("ERR_HTTP2_SESSION_ERROR"),
        H2Failure::Canceled => Some("ERR_HTTP2_STREAM_CANCEL"),
        H2Failure::Protocol => Some("ERR_HTTP2_ERROR"),
      },
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderWsTransportError {
  pub message: String,
  pub close_code: Option<u16>,
}

impl ProviderWsTransportError {
  #[must_use]
  pub fn error_name(&self) -> &'static str {
    if self.close_code.is_some() {
      "WebSocketCloseError"
    } else {
      "Error"
    }
  }
}

impl std::fmt::Display for ProviderWsTransportError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for ProviderWsTransportError {}

#[derive(Debug, Clone, PartialEq)]
pub enum ProviderError {
  StreamFailure(StreamFailureError),
  Http(ProviderHttpError),
  Connection(ProviderConnectionError),
  Transport(ProviderWsTransportError),
  Message(String),
  Aborted,
}

impl ProviderError {
  fn raw_message(&self) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    match self {
      Self::StreamFailure(failure) => Cow::Borrowed(&failure.message),
      Self::Http(http) => Cow::Borrowed(&http.message),
      Self::Connection(connection) => Cow::Owned(connection.message()),
      Self::Transport(transport) => Cow::Borrowed(&transport.message),
      Self::Message(message) => Cow::Borrowed(message),
      Self::Aborted => Cow::Borrowed("Request was aborted"),
    }
  }
}

impl std::fmt::Display for ProviderError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.raw_message())
  }
}

impl std::error::Error for ProviderError {}

impl ProviderError {
  #[must_use]
  pub fn from_http_status_body(
    status: u16,
    body: &str,
    headers: std::collections::HashMap<String, String>,
  ) -> Self {
    let message = if body.trim().is_empty() {
      format!("{status}")
    } else {
      format!("{status} {body}")
    };
    let http_error = ProviderHttpError {
      message,
      status: Some(status),
      body: Some(body.to_string()),
      headers,
      request_id: None,
      sdk_name: None,
      retry_after_ms: None,
      provider_error_type: None,
    };
    if let Some(message) = extract_parts_from_http(&http_error).message {
      ProviderError::Http(ProviderHttpError {
        message,
        ..http_error
      })
    } else {
      ProviderError::Http(http_error)
    }
  }
}

impl From<StreamFailureError> for ProviderError {
  fn from(value: StreamFailureError) -> Self {
    ProviderError::StreamFailure(value)
  }
}

impl From<ProviderHttpError> for ProviderError {
  fn from(value: ProviderHttpError) -> Self {
    ProviderError::Http(value)
  }
}

#[must_use]
pub fn stream_failure_message(info: &StreamFailureInfo, detail: Option<&str>) -> String {
  rules::message(&rules::Qualified {
    kind: info.kind,
    provider_error_type: info.provider_error_type.as_deref(),
    status: info.status,
    detail,
    request_id: info.request_id.as_deref(),
  })
}

#[must_use]
pub fn classify_stream_failure(
  provider_error_type: Option<&str>,
  status: Option<u16>,
) -> StreamFailureKind {
  rules::classify(provider_error_type, status)
}

pub fn stream_failure_from_stop_reason(
  raw_stop_reason: Option<&str>,
  request_id: Option<&str>,
) -> StreamFailureError {
  let (kind, message) = rules::from_stop(raw_stop_reason, request_id);
  StreamFailureError {
    message,
    info: StreamFailureInfo {
      kind,
      provider_error_type: raw_stop_reason.map(str::to_owned),
      request_id: request_id.map(str::to_owned),
      ..StreamFailureInfo::unknown()
    },
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenStreamBlock {
  Thinking,
  Text,
  ToolCall,
  None,
}

/// The compiled-core block for each [`OpenStreamBlock`].
const OPEN_STREAM_BLOCKS: [rules::Block; 4] = [
  rules::Block::Thinking,
  rules::Block::Text,
  rules::Block::ToolCall,
  rules::Block::None,
];

/// Failure for a stream the provider ended without its terminal marker:
/// the connection closed mid-block with no stop signal and no error frame
/// (the silent drop class: the turn would otherwise settle as a completed
/// message with no error anywhere). Retryable by nature — the auto-retry
/// arms re-issue the same request — and disclosed as the `stream_drop`
/// class when the retries exhaust.
#[must_use]
pub fn stream_drop_failure(open_block: OpenStreamBlock) -> StreamFailureError {
  let block = OPEN_STREAM_BLOCKS[open_block as usize];
  StreamFailureError {
    message: rules::dropped(block),
    info: StreamFailureInfo {
      kind: StreamFailureKind::StreamDrop,
      provider_error_type: Some("stream_drop".to_string()),
      ..StreamFailureInfo::unknown()
    },
  }
}

#[must_use]
pub fn stream_stalled_failure(idle_timeout_ms: f64) -> StreamFailureError {
  #[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "an idle deadline is a whole, positive number of ms"
  )]
  let recorded = idle_timeout_ms.max(0.0).round() as u64;
  StreamFailureError {
    message: rules::stalled(&crate::utils::js::number_to_js_string(idle_timeout_ms)),
    info: StreamFailureInfo {
      kind: StreamFailureKind::StreamStalled,
      idle_timeout_ms: Some(recorded),
      ..StreamFailureInfo::unknown()
    },
  }
}

#[must_use]
pub fn stream_repeating_failure(limit: u32, period: u32, line: &str) -> StreamFailureError {
  let shown = rules::shown(line);
  let (message, period) = rules::repeating(limit, period, &format!("{shown:?}"));
  StreamFailureError {
    message,
    info: StreamFailureInfo {
      kind: StreamFailureKind::StreamRepeating,
      repeated: Some(RepeatedLines {
        period,
        line: shown,
      }),
      ..StreamFailureInfo::unknown()
    },
  }
}

const MAX_RAW_LENGTH: usize = 2000;

#[must_use]
pub fn truncate_raw_payload(raw: &str) -> String {
  if utf16_len(raw) > MAX_RAW_LENGTH {
    format!("{}\u{2026}", utf16_prefix(raw, MAX_RAW_LENGTH))
  } else {
    raw.to_string()
  }
}

mod http_retry;
use http_retry::header_value;
pub(crate) use http_retry::parse_retry_after_ms;

struct ExtractedParts {
  info: StreamFailureInfo,
  message: Option<String>,
  code: Option<DiagnosticCode>,
}

fn http_body(error: &ProviderHttpError) -> Option<JsonValue> {
  let mut parsed = error
    .body
    .as_deref()
    .and_then(|body| serde_json::from_str::<JsonValue>(body).ok())?;
  if let Some(node) = parsed.get_mut("error").filter(|node| node.is_object()) {
    return Some(node.take());
  }
  Some(parsed)
}

fn http_body_type(node: &JsonValue) -> Option<&str> {
  node
    .get("type")
    .or_else(|| node.get("code"))
    .and_then(JsonValue::as_str)
}

impl ProviderHttpError {
  #[must_use]
  pub fn structured_kind(&self) -> StreamFailureKind {
    let body = http_body(self);
    let kind = body
      .as_ref()
      .and_then(http_body_type)
      .or(self.provider_error_type.as_deref())
      .or(self.sdk_name.as_deref());
    rules::classify(kind, self.status)
  }
}

fn extract_parts_from_http(error: &ProviderHttpError) -> ExtractedParts {
  let parsed = http_body(error);
  let node = parsed.as_ref();
  let body_type = node.and_then(http_body_type);
  let body_message = node
    .and_then(|node| node.get("message"))
    .and_then(JsonValue::as_str);

  let request_id = error.request_id.as_deref().or_else(|| {
    header_value(&error.headers, "request-id")
      .or_else(|| header_value(&error.headers, "x-request-id"))
  });
  let retry_after_ms = error
    .retry_after_ms
    .or_else(|| parse_retry_after_ms(&error.headers));
  let cause = rules::http(&rules::HttpFacts {
    message: &error.message,
    status: error.status,
    body_type,
    body_message,
    code: error.provider_error_type.as_deref(),
    sdk_name: error.sdk_name.as_deref(),
    request_id,
  });
  ExtractedParts {
    // Keep the specific wire code even when a broader type owns classification.
    code: parsed.and_then(|mut node| match node.get_mut("code")?.take() {
      JsonValue::String(code) if cause.provider_error_type.as_deref() != Some(code.as_str()) => {
        Some(DiagnosticCode::String(code))
      }
      _ => None,
    }),
    info: StreamFailureInfo {
      kind: cause.kind,
      provider_error_type: cause.provider_error_type,
      status: error.status,
      request_id: request_id.map(str::to_owned),
      retry_after_ms,
      raw: None,
      repeated: None,
      idle_timeout_ms: None,
    },
    message: cause.message,
  }
}

pub fn extract_stream_failure_info(error: &ProviderError) -> StreamFailureInfo {
  match error {
    ProviderError::StreamFailure(failure) => failure.info.clone(),
    ProviderError::Http(http) => extract_parts_from_http(http).info,
    ProviderError::Connection(connection) => StreamFailureInfo {
      provider_error_type: connection.error_code().map(str::to_string),
      ..StreamFailureInfo::unknown()
    },
    ProviderError::Transport(transport) => StreamFailureInfo {
      provider_error_type: (transport.error_name() != "Error")
        .then(|| transport.error_name().to_string()),
      ..StreamFailureInfo::unknown()
    },
    ProviderError::Message(message) => StreamFailureInfo {
      kind: classify_stream_failure(Some(message), None),
      ..StreamFailureInfo::unknown()
    },
    ProviderError::Aborted => StreamFailureInfo::unknown(),
  }
}

#[must_use]
pub fn format_stream_failure_message(error: &ProviderError) -> String {
  if let ProviderError::Http(http) = error {
    return extract_parts_from_http(http)
      .message
      .unwrap_or_else(|| http.message.clone());
  }

  error.raw_message().into_owned()
}

pub(crate) fn diagnostic_error_info(error: &ProviderError) -> DiagnosticErrorInfo {
  let message = error.to_string();
  let (name, code) = match error {
    ProviderError::StreamFailure(_) => (Some("StreamFailureError".to_string()), None),
    ProviderError::Http(http) => (
      Some(http.sdk_name.clone().unwrap_or_else(|| "Error".to_string())),
      None,
    ),
    ProviderError::Connection(connection) => (Some(connection.error_name().to_string()), None),
    ProviderError::Transport(transport) => (
      Some(transport.error_name().to_string()),
      transport
        .close_code
        .map(|code| DiagnosticCode::Number(f64::from(code))),
    ),
    ProviderError::Message(_) => (None, None),
    ProviderError::Aborted => (Some("AbortError".to_string()), None),
  };
  DiagnosticErrorInfo {
    name,
    message,
    stack: None,
    code,
  }
}

pub fn record_stream_failure(
  model: (&str, &str, &str),
  output: &mut AssistantMessage,
  error: &ProviderError,
) {
  if output.stop_reason != StopReason::Error {
    return;
  }
  let mut diagnostic = diagnostic_error_info(error);
  let info = if let ProviderError::Http(http) = error {
    let parts = extract_parts_from_http(http);
    diagnostic.code = parts.code;
    parts.info
  } else {
    extract_stream_failure_info(error)
  };
  let details = serde_json::to_value(&info)
    .ok()
    .and_then(|value| value.as_object().cloned());
  append_assistant_message_diagnostic(
    output,
    AssistantMessageDiagnostic {
      kind: DiagnosticKind::ProviderStreamFailure,
      error: Some(diagnostic),
      details,
    },
  );
  let raw_message = error.to_string();
  let error_message = output.error_message.as_deref().unwrap_or_default();
  let cause = (raw_message != error_message).then(|| truncate_raw_payload(&raw_message));
  tracing::error!(
      target: "ai.provider",
      provider = model.0,
      model = model.1,
      api = model.2,
      kind = info.kind.as_str(),
      providerErrorType = info.provider_error_type.as_deref(),
      status = info.status,
      requestId = info.request_id.as_deref(),
      errorMessage = output.error_message.as_deref(),
      cause = cause.as_deref(),
      "provider stream failure"
  );
}

#[cfg(test)]
mod tests;
