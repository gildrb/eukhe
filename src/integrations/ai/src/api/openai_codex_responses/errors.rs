use eukhe_bend::rules::err_text::{self, Rule};
use eukhe_types::pi_ai::{DiagnosticCode, JsonValue};
use reqwest::header::HeaderMap;

use crate::utils::diagnostics::{
  error_name, format_thrown_value, ErrorObject, Thrown, ThrownValue,
};
use crate::utils::js::{js_to_string, js_trim, js_truthy, number_to_js_string, number_with_radix};
use crate::utils::provider_retry::parse_http_date;
use crate::utils::stream_failure::{ProviderError, ProviderHttpError, ProviderWsTransportError};

use super::{clock_ms, DEFAULT_MAX_RETRY_DELAY_MS};

pub(crate) const CODEX_API_ERROR: &str = "CodexApiError";
pub(crate) const CODEX_PROTOCOL_ERROR: &str = "CodexProtocolError";
pub(crate) const PROVIDER_STREAM_EVENT_CALLBACK_ERROR: &str = "ProviderStreamEventCallbackError";
pub(crate) const WEBSOCKET_CLOSE_ERROR: &str = "WebSocketCloseError";

const WEBSOCKET_CONNECTION_LIMIT_REACHED_CODE: &str = "websocket_connection_limit_reached";
const PREVIOUS_RESPONSE_NOT_FOUND_CODE: &str = "previous_response_not_found";
const WEBSOCKET_MESSAGE_TOO_BIG_CLOSE_CODE: u16 = 1009;

pub(crate) const REQUEST_ABORTED: &str = "Request was aborted";

pub(crate) fn aborted_error() -> Thrown {
  ErrorObject::new(REQUEST_ABORTED).thrown()
}

pub(super) fn model_error_code<'a>(
  code: Option<&'a str>,
  message: &str,
  model: &str,
) -> Option<&'a str> {
  // Older Codex responses omit the code. Match the entire wire value for this request.
  if matches!(code, None | Some("invalid_request_error"))
    && message
      .strip_prefix("The '")
      .and_then(|text| text.strip_prefix(model))
      == Some("' model is not supported when using Codex with a ChatGPT account.")
  {
    return Some("model_not_supported");
  }
  code
}

pub(crate) fn codex_api_error(message: String, code: Option<String>) -> Thrown {
  let error = ErrorObject::named(CODEX_API_ERROR, message);
  if let Some(code) = code {
    error.with_code(DiagnosticCode::String(code))
  } else {
    error
  }
  .thrown()
}

pub(crate) fn codex_protocol_error(message: String) -> Thrown {
  ErrorObject::named(CODEX_PROTOCOL_ERROR, message).thrown()
}

pub(crate) fn provider_stream_event_callback_error(cause: &Thrown) -> Thrown {
  ErrorObject::named(
    PROVIDER_STREAM_EVENT_CALLBACK_ERROR,
    format_thrown_value(cause),
  )
  .thrown()
}

pub(crate) fn websocket_close_error(message: String, code: Option<u16>) -> Thrown {
  let error = ErrorObject::named(WEBSOCKET_CLOSE_ERROR, message);
  if let Some(code) = code {
    error.with_code(DiagnosticCode::Number(f64::from(code)))
  } else {
    error
  }
  .thrown()
}

fn string_code(code: Option<&DiagnosticCode>) -> Option<&str> {
  if let Some(DiagnosticCode::String(code)) = code {
    Some(code)
  } else {
    None
  }
}

fn codex_error_code<'a>(error: &'a Thrown, name: &str) -> Option<&'a str> {
  let object = error.downcast_ref::<ErrorObject>()?;
  if object.name != name {
    return None;
  }
  string_code(object.code.as_ref())
}

fn has_error_name(error: &Thrown, name: &str) -> bool {
  error
    .downcast_ref::<ErrorObject>()
    .is_some_and(|object| object.name == name)
}

pub(crate) fn is_codex_non_transport_error(error: &Thrown) -> bool {
  [
    CODEX_API_ERROR,
    CODEX_PROTOCOL_ERROR,
    PROVIDER_STREAM_EVENT_CALLBACK_ERROR,
  ]
  .iter()
  .any(|name| has_error_name(error, name))
}

pub(crate) fn is_websocket_connection_limit_reached_error(error: &Thrown) -> bool {
  codex_error_code(error, CODEX_API_ERROR) == Some(WEBSOCKET_CONNECTION_LIMIT_REACHED_CODE)
}

pub(crate) fn is_previous_response_not_found_error(error: &Thrown) -> bool {
  codex_error_code(error, CODEX_API_ERROR) == Some(PREVIOUS_RESPONSE_NOT_FOUND_CODE)
}

pub(crate) fn extract_websocket_error(message: Option<&str>) -> Thrown {
  let message = message
    .filter(|message| !message.is_empty())
    .unwrap_or("WebSocket error");
  ErrorObject::new(message).thrown()
}

pub(crate) fn extract_websocket_close_error(code: Option<u16>, reason: Option<&str>) -> Thrown {
  let code_text = code.map_or_else(String::new, |code| format!(" {code}"));
  let reason = reason.filter(|reason| !reason.is_empty());
  let reason_text = if let Some(reason) = reason {
    format!(" {reason}")
  } else if code == Some(WEBSOCKET_MESSAGE_TOO_BIG_CLOSE_CODE) {
    " message too big".to_owned()
  } else {
    String::new()
  };
  let message = format!("WebSocket closed{code_text}{reason_text}");
  websocket_close_error(js_trim(&message).to_owned(), code)
}

fn is_terminal_rate_limit_error(error_text: &str) -> bool {
  err_text::holds(Rule::CodexTerminal, &[error_text])
}

pub(crate) fn is_retryable_error(status: u16, error_text: &str) -> bool {
  if status == 429 && is_terminal_rate_limit_error(error_text) {
    return false;
  }
  matches!(status, 429 | 500 | 502 | 503 | 504)
    || err_text::holds(Rule::CodexRetryable, &[error_text])
}

pub(crate) fn js_number(text: &str) -> f64 {
  number_with_radix(text, |digits, radix| {
    digits
      .chars()
      .try_fold(0.0, |value, character| {
        character
          .to_digit(radix)
          .map(|digit| value * f64::from(radix) + f64::from(digit))
      })
      .unwrap_or(f64::NAN)
  })
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
  headers.get(name).and_then(|value| value.to_str().ok())
}

pub(crate) fn get_retry_after_delay_ms(headers: &HeaderMap) -> Option<f64> {
  header(headers, "retry-after-ms")
    .map(js_number)
    .filter(|millis| millis.is_finite())
    .map(|millis| millis.max(0.0))
    .or_else(|| {
      header(headers, "retry-after")
        .filter(|value| !value.is_empty())
        .and_then(|retry_after| {
          let seconds = js_number(retry_after);
          if seconds.is_finite() {
            Some((seconds * 1000.0).max(0.0))
          } else {
            parse_http_date(retry_after).map(|date| (date - clock_ms()).max(0.0))
          }
        })
    })
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub(crate) struct RetryDelayExceededError(pub String);

pub(crate) fn validate_retry_delay_ms(
  delay_ms: f64,
  max_retry_delay_ms: Option<f64>,
) -> Result<f64, Thrown> {
  let max_retry_delay_ms = max_retry_delay_ms.unwrap_or(DEFAULT_MAX_RETRY_DELAY_MS);
  if max_retry_delay_ms > 0.0 && delay_ms > max_retry_delay_ms {
    return Err(crate::utils::diagnostics::thrown(RetryDelayExceededError(
      format!(
        "Server requested {}s retry delay (max: {}s)",
        number_to_js_string((delay_ms / 1000.0).ceil()),
        number_to_js_string((max_retry_delay_ms / 1000.0).ceil()),
      ),
    )));
  }
  Ok(delay_ms)
}

pub(crate) fn is_abort_error(error: &Thrown) -> bool {
  if error.is::<ThrownValue>() {
    return false;
  }
  error_name(error.as_ref()) == "AbortError" || error.to_string() == REQUEST_ABORTED
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ErrorResponseInfo {
  pub message: String,
  pub friendly_message: Option<String>,
  pub code: Option<String>,
}

fn or_value<'a>(
  left: Option<&'a JsonValue>,
  right: Option<&'a JsonValue>,
) -> Option<&'a JsonValue> {
  left.filter(|value| js_truthy(value)).or(right)
}

fn js_round(value: f64) -> f64 {
  (value + 0.5).floor()
}

pub(crate) fn parse_error_response(
  raw: &str,
  status: u16,
  status_text: &str,
  model: &str,
) -> ErrorResponseInfo {
  let mut message = [raw, status_text]
    .into_iter()
    .find(|value| !value.is_empty())
    .unwrap_or("Request failed")
    .to_owned();
  let mut friendly_message = None;
  let mut code_text = None;

  let parsed = serde_json::from_str::<JsonValue>(raw).ok();
  let err = parsed
    .as_ref()
    .and_then(|parsed| parsed.as_object())
    .and_then(|object| object.get("error"))
    .filter(|err| js_truthy(err));
  if let Some(err) = err {
    let field = |name: &str| err.as_object().and_then(|object| object.get(name));
    let code = or_value(field("code"), field("type"))
      .and_then(JsonValue::as_str)
      .unwrap_or_default();
    if err_text::holds(Rule::CodexUsageCode, &[code]) || status == 429 {
      let plan = field("plan_type")
        .filter(|plan| js_truthy(plan))
        .map_or_else(String::new, |plan| {
          format!(" ({} plan)", js_to_string(plan).to_lowercase())
        });
      let mins = field("resets_at")
        .filter(|resets_at| js_truthy(resets_at))
        .and_then(JsonValue::as_f64)
        .map(|resets_at| js_round((resets_at * 1000.0 - clock_ms()) / 60000.0).max(0.0));
      let when = mins.map_or_else(String::new, |mins| {
        format!(" Try again in ~{} min.", number_to_js_string(mins))
      });
      friendly_message = Some(
        js_trim(&format!(
          "You have hit your ChatGPT usage limit{plan}.{when}"
        ))
        .to_owned(),
      );
    }
    message = if let Some(value) = field("message").filter(|value| js_truthy(value)) {
      js_to_string(value)
    } else {
      friendly_message.clone().unwrap_or(message)
    };
    code_text = (!code.is_empty()).then_some(code);
  }
  if status == 400 {
    let detail = match &parsed {
      None => Some(raw),
      Some(value) if err.is_none() => value.get("detail").and_then(JsonValue::as_str),
      Some(_) => err.and_then(|err| err.get("message")?.as_str()),
    };
    if let Some(detail) = detail {
      code_text = model_error_code(code_text, detail, model);
    }
  }

  ErrorResponseInfo {
    message,
    friendly_message,
    code: code_text.map(str::to_owned),
  }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub(crate) struct CodexHttpError {
  pub message: String,
  pub status: u16,
  pub code: Option<String>,
  pub retry_after_ms: Option<f64>,
}

pub(crate) fn to_provider_error(error: &Thrown) -> ProviderError {
  if let Some(provider_error) = error.downcast_ref::<ProviderError>() {
    return provider_error.clone();
  }
  if let Some(http) = error.downcast_ref::<CodexHttpError>() {
    return ProviderError::Http(ProviderHttpError {
      message: http.message.clone(),
      status: Some(http.status),
      body: None,
      headers: std::collections::HashMap::new(),
      request_id: None,
      sdk_name: Some(CODEX_API_ERROR.to_owned()),
      // A finite, non-negative millisecond delay; whole milliseconds are the unit.
      #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
      retry_after_ms: http.retry_after_ms.map(|ms| ms as u64),
      provider_error_type: http.code.clone(),
    });
  }
  if let Some(object) = error.downcast_ref::<ErrorObject>() {
    if matches!(object.name.as_str(), CODEX_API_ERROR | CODEX_PROTOCOL_ERROR) {
      return ProviderError::Http(ProviderHttpError {
        message: object.message.clone(),
        status: None,
        body: None,
        headers: std::collections::HashMap::new(),
        request_id: None,
        sdk_name: Some(object.name.clone()),
        retry_after_ms: None,
        provider_error_type: string_code(object.code.as_ref()).map(str::to_owned),
      });
    }
    if object.name == WEBSOCKET_CLOSE_ERROR {
      return ProviderError::Transport(ProviderWsTransportError {
        message: object.message.clone(),
        close_code: match object.code {
          // Close codes are u16 by construction.
          #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
          Some(DiagnosticCode::Number(code)) => Some(code as u16),
          Some(DiagnosticCode::String(_)) | None => None,
        },
      });
    }
  }
  ProviderError::Message(format_thrown_value(error))
}
