use std::error::Error;
use std::sync::Arc;

use eukhe_chord::context::{AbortError, AbortReason};

use eukhe_types::pi_ai::{AssistantMessage, JsonObject, JsonValue};
pub use eukhe_types::pi_ai::{
  AssistantMessageDiagnostic, DiagnosticCode, DiagnosticErrorInfo, DiagnosticKind,
};

use super::js::js_to_string;
use super::models_error::ModelsError;

pub type Thrown = AbortReason;

#[derive(Debug, Clone, PartialEq)]
pub enum SdkValue {
  Json(JsonValue),
  Stream,
  Instance,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SdkResponse {
  pub status_code: Option<JsonValue>,
  pub body: Option<SdkValue>,
}

#[derive(Debug, Clone, PartialEq, Default, thiserror::Error)]
#[error("{message}")]
pub struct ErrorObject {
  pub name: String,
  pub message: String,
  pub code: Option<DiagnosticCode>,
  pub status_code: Option<JsonValue>,
  pub status: Option<Option<JsonValue>>,
  pub headers: Option<Option<reqwest::header::HeaderMap>>,
  pub body: Option<SdkValue>,
  pub error: Option<SdkValue>,
  pub metadata_http_status_code: Option<JsonValue>,
  pub response: Option<SdkResponse>,
}

impl ErrorObject {
  #[must_use]
  pub fn new(message: impl Into<String>) -> Self {
    Self::named("Error", message)
  }

  #[must_use]
  pub fn named(name: impl Into<String>, message: impl Into<String>) -> Self {
    Self {
      name: name.into(),
      message: message.into(),
      ..Self::default()
    }
  }

  #[must_use]
  pub fn with_code(mut self, code: DiagnosticCode) -> Self {
    self.code = Some(code);
    self
  }

  #[must_use]
  pub fn thrown(self) -> Thrown {
    Arc::new(self)
  }
}

#[must_use]
pub fn type_error(message: impl Into<String>) -> Thrown {
  ErrorObject::named("TypeError", message).thrown()
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{}", js_to_string(.0))]
pub struct ThrownValue(pub JsonValue);

impl ThrownValue {
  #[must_use]
  pub fn string(text: impl Into<String>) -> Self {
    Self(JsonValue::String(text.into()))
  }

  #[must_use]
  pub fn thrown(self) -> Thrown {
    Arc::new(self)
  }
}

#[must_use]
pub fn thrown(error: impl Error + Send + Sync + 'static) -> Thrown {
  Arc::new(error)
}

#[must_use]
pub fn error_name(error: &(dyn Error + 'static)) -> String {
  error
    .downcast_ref::<ErrorObject>()
    .map(|object| object.name.clone())
    .or_else(|| {
      error
        .is::<ModelsError>()
        .then_some("ModelsError".to_owned())
    })
    .or_else(|| error.is::<AbortError>().then_some("AbortError".to_owned()))
    .unwrap_or_else(|| "Error".to_owned())
}

fn error_code(error: &(dyn Error + 'static)) -> Option<DiagnosticCode> {
  error
    .downcast_ref::<ErrorObject>()
    .and_then(|object| object.code.clone())
    .or_else(|| {
      error
        .downcast_ref::<ModelsError>()
        .map(|models_error| DiagnosticCode::String(models_error.code.as_str().to_owned()))
    })
}

fn message_or_name(message: String, name: impl FnOnce() -> String) -> String {
  if message.is_empty() {
    name()
  } else {
    message
  }
}

#[must_use]
pub fn format_thrown_value(value: &Thrown) -> String {
  value.downcast_ref::<ThrownValue>().map_or_else(
    || message_or_name(value.to_string(), || error_name(value.as_ref())),
    |ThrownValue(value)| js_to_string(value),
  )
}

#[must_use]
pub fn extract_diagnostic_error(error: &Thrown) -> DiagnosticErrorInfo {
  if error.is::<ThrownValue>() {
    return DiagnosticErrorInfo {
      name: Some("ThrownValue".to_owned()),
      message: format_thrown_value(error),
      stack: None,
      code: None,
    };
  }
  let name = error_name(error.as_ref());
  let message = error.to_string();
  DiagnosticErrorInfo {
    message: message_or_name(message, || name.clone()),
    name: (!name.is_empty()).then_some(name),
    stack: None,
    code: error_code(error.as_ref()),
  }
}

#[must_use]
pub fn create_assistant_message_diagnostic(
  kind: DiagnosticKind,
  error: &Thrown,
  details: Option<JsonObject>,
) -> AssistantMessageDiagnostic {
  AssistantMessageDiagnostic {
    kind,
    error: Some(extract_diagnostic_error(error)),
    details,
  }
}

pub fn append_assistant_message_diagnostic(
  message: &mut AssistantMessage,
  diagnostic: AssistantMessageDiagnostic,
) {
  message
    .diagnostics
    .get_or_insert_with(Vec::new)
    .push(diagnostic);
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::*;
  use crate::utils::models_error::ModelsErrorCode;
  use crate::utils::test_support::faux_text_message;

  #[test]
  fn formats_thrown_values_like_js() {
    assert_eq!(
      format_thrown_value(&ErrorObject::new("boom").thrown()),
      "boom"
    );
    assert_eq!(format_thrown_value(&type_error("")), "TypeError");
    assert_eq!(
      format_thrown_value(&ThrownValue::string("text").thrown()),
      "text"
    );
    assert_eq!(
      format_thrown_value(&ThrownValue(json!(1.5)).thrown()),
      "1.5"
    );
    assert_eq!(
      format_thrown_value(&ThrownValue(json!({ "a": 1 })).thrown()),
      "[object Object]"
    );
    assert_eq!(
      format_thrown_value(&ThrownValue(json!([1, null, "x"])).thrown()),
      "1,,x"
    );
  }

  #[test]
  fn extracts_diagnostic_errors() {
    assert_eq!(
      extract_diagnostic_error(&ThrownValue::string("oops").thrown()),
      DiagnosticErrorInfo {
        name: Some("ThrownValue".into()),
        message: "oops".into(),
        stack: None,
        code: None,
      }
    );
    let error = ErrorObject::named("SystemError", "")
      .with_code(DiagnosticCode::String("ECONNRESET".into()))
      .thrown();
    assert_eq!(
      extract_diagnostic_error(&error),
      DiagnosticErrorInfo {
        name: Some("SystemError".into()),
        message: "SystemError".into(),
        stack: None,
        code: Some(DiagnosticCode::String("ECONNRESET".into())),
      }
    );
    let models_error = thrown(ModelsError::new(ModelsErrorCode::Auth, "no key"));
    assert_eq!(
      extract_diagnostic_error(&models_error),
      DiagnosticErrorInfo {
        name: Some("ModelsError".into()),
        message: "no key".into(),
        stack: None,
        code: Some(DiagnosticCode::String("auth".into())),
      }
    );
    assert_eq!(
      extract_diagnostic_error(&thrown(eukhe_chord::context::AbortError))
        .name
        .as_deref(),
      Some("AbortError")
    );
  }

  #[test]
  fn creates_and_appends_diagnostics() {
    let mut message = faux_text_message("x");
    let details: JsonObject = json!({ "attempt": 1 }).as_object().unwrap().clone();
    let diagnostic = create_assistant_message_diagnostic(
      DiagnosticKind::Retry,
      &ErrorObject::new("boom").thrown(),
      Some(details),
    );
    assert_eq!(diagnostic.kind, DiagnosticKind::Retry);
    assert_eq!(diagnostic.error.as_ref().unwrap().message, "boom");
    append_assistant_message_diagnostic(&mut message, diagnostic.clone());
    append_assistant_message_diagnostic(&mut message, diagnostic.clone());
    assert_eq!(
      message.diagnostics,
      Some(vec![diagnostic.clone(), diagnostic])
    );
  }
}
