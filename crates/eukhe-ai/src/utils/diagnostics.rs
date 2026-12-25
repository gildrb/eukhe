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
#[path = "diagnostics_tests.rs"]
mod tests;
