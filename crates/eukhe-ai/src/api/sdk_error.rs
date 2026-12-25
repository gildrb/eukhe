use eukhe_types::pi_ai::JsonValue;

use crate::utils::js::{js_truthy, json_stringify};

/// The message for a failed request.
pub(crate) fn sdk_error_message(
  status: Option<u16>,
  error: Option<&JsonValue>,
  message: Option<&str>,
) -> String {
  let text: Option<String> = error
    .and_then(|error| error.get("message"))
    .filter(|value| js_truthy(value))
    .map(|value| match value {
      JsonValue::String(text) => text.clone(),
      other => json_stringify(other),
    })
    .or_else(|| error.filter(|error| js_truthy(error)).map(json_stringify))
    .or_else(|| message.map(str::to_owned));
  let text = text.filter(|text| !text.is_empty());
  match (status.filter(|status| *status != 0), text) {
    (Some(status), Some(text)) => format!("{status} {text}"),
    (Some(status), None) => format!("{status} status code (no body)"),
    (None, Some(text)) => text,
    (None, None) => "(no status code or body)".to_owned(),
  }
}

#[cfg(test)]
#[path = "sdk_error_tests.rs"]
mod tests;
