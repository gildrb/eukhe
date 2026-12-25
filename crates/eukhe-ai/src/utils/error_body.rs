use eukhe_bend::rules::error_body::{self as rules, Probe, Shown};
use eukhe_types::pi_ai::JsonValue;

use super::diagnostics::{ErrorObject, SdkValue, Thrown, ThrownValue};
use super::js::{json_stringify, number_to_js_string};

#[derive(Debug, Clone, PartialEq)]
pub struct NormalizedProviderError {
  pub status: Option<f64>,
  pub body: Option<String>,
  pub message: String,
  pub message_carries_body: bool,
}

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

fn number_property(value: Option<&JsonValue>) -> Option<f64> {
  value.and_then(JsonValue::as_f64)
}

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

#[must_use]
pub fn provider_error_display(error: &Thrown, prefix: Option<&str>) -> String {
  format_provider_error(&normalize_provider_error(error), prefix)
}

#[must_use]
pub fn truncate_error_text(text: &str, max_chars: usize) -> String {
  rules::truncate(text, max_chars)
}

#[must_use]
pub fn safe_json_stringify(value: &JsonValue) -> String {
  json_stringify(value)
}

#[cfg(test)]
#[path = "error_body_tests.rs"]
mod tests;
