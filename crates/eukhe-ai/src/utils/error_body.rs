use eukhe_bend::rules::error_body::{self as rules, Probe, Shown};
use eukhe_types::pi_ai::JsonValue;

use super::diagnostics::{ErrorObject, SdkValue, Thrown, ThrownValue};
use super::js::{json_stringify, number_to_js_string};

/// A provider error reduced to what display strings need.
#[derive(Debug, Clone, PartialEq)]
pub struct NormalizedProviderError {
  /// HTTP status code, when one could be extracted.
  pub status: Option<f64>,
  /// Raw HTTP body reason, trimmed and truncated to the cap.
  pub body: Option<String>,
  /// `error.message`, or `safeJsonStringify(error)` for a non-`Error` throw.
  pub message: String,
  /// True when `message` already contains the body (no separate body to add).
  pub message_carries_body: bool,
}

/// TS `normalizeProviderError`.
#[must_use]
pub fn normalize_provider_error(error: &Thrown) -> NormalizedProviderError {
  if let Some(ThrownValue(value)) = error.downcast_ref::<ThrownValue>() {
    return NormalizedProviderError {
      status: None,
      body: None,
      message: safe_json_stringify(value),
      message_carries_body: false,
    };
  }
  let message = error.to_string();
  let Some(object) = error.downcast_ref::<ErrorObject>() else {
    return NormalizedProviderError {
      status: None,
      body: None,
      message,
      message_carries_body: true,
    };
  };
  let body = Place::of(object.body.as_ref());
  let parsed = Place::of(object.error.as_ref());
  let response = Place::of(
    object
      .response
      .as_ref()
      .and_then(|response| response.body.as_ref()),
  );
  let body = rules::body(body.probe(), parsed.probe(), response.probe());
  let message_carries_body = body.as_deref().is_none_or(|body| message.contains(body));
  NormalizedProviderError {
    status: extract_status(object),
    body,
    message,
    message_carries_body,
  }
}

/// What one place of the error holds, owned: a JSON string, or a plain
/// object with a key serialized (class instances and streams never count:
/// serializing them yields internals noise that would replace the real
/// message).
enum Place {
  Nothing,
  Text(String),
  Object(String),
}

impl Place {
  fn of(value: Option<&SdkValue>) -> Place {
    match value {
      Some(SdkValue::Json(JsonValue::String(text))) => Place::Text(text.clone()),
      Some(SdkValue::Json(JsonValue::Object(object))) if !object.is_empty() => {
        Place::Object(json_stringify(&JsonValue::Object(object.clone())))
      }
      Some(SdkValue::Json(_) | SdkValue::Stream | SdkValue::Instance) | None => Place::Nothing,
    }
  }

  fn probe(&self) -> Probe<'_> {
    match self {
      Place::Nothing => Probe::Nothing,
      Place::Text(text) => Probe::Text(text),
      Place::Object(text) => Probe::Object(text),
    }
  }
}

/// `typeof value === "number"`.
fn number_property(value: Option<&JsonValue>) -> Option<f64> {
  value.and_then(JsonValue::as_f64)
}

/// Probe the HTTP status, first numeric hit wins, in SDK-field order:
/// `statusCode` (Mistral) → `status` (`openai`, `@google/genai`) →
/// `$metadata.httpStatusCode` (Bedrock) → `$response.statusCode` (Bedrock).
fn extract_status(error: &ErrorObject) -> Option<f64> {
  number_property(error.status_code.as_ref())
    .or_else(|| number_property(error.status.as_ref().and_then(Option::as_ref)))
    .or_else(|| number_property(error.metadata_http_status_code.as_ref()))
    .or_else(|| {
      number_property(
        error
          .response
          .as_ref()
          .and_then(|response| response.status_code.as_ref()),
      )
    })
}

/// Compose a display string from a normalized error: `"<status>: <body>"`
/// or `"<prefix> (<status>): <body>"` when the message lacks the body, else
/// the message (after the prefix and the status when both are given).
#[must_use]
pub fn format_provider_error(norm: &NormalizedProviderError, prefix: Option<&str>) -> String {
  let status = norm.status.map(number_to_js_string);
  rules::show(&Shown {
    carried: norm.message_carries_body,
    status: status.as_deref(),
    body: norm.body.as_deref(),
    prefix,
    message: &norm.message,
  })
}

/// The display string of a provider error: [`normalize_provider_error`],
/// then [`format_provider_error`]. Every caller that shows a failed request
/// goes through here, so the normalize/show pairing is decided once.
#[must_use]
pub fn provider_error_display(error: &Thrown, prefix: Option<&str>) -> String {
  format_provider_error(&normalize_provider_error(error), prefix)
}

/// Truncate `text` to `max_chars` UTF-16 code units with a marker.
#[must_use]
pub fn truncate_error_text(text: &str, max_chars: usize) -> String {
  rules::truncate(text, max_chars)
}

/// `JSON.stringify(value)` (a JSON value always serializes).
#[must_use]
pub fn safe_json_stringify(value: &JsonValue) -> String {
  json_stringify(value)
}

#[cfg(test)]
#[path = "error_body_tests.rs"]
mod tests;
