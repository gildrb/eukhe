use std::error::Error;
use std::fmt;

use super::diagnostics::{format_thrown_value, Thrown};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelsErrorCode {
  ModelSource,
  ModelValidation,
  Provider,
  Stream,
  Auth,
  Oauth,
}

impl ModelsErrorCode {
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    const NAMES: [&str; 6] = [
      "model_source",
      "model_validation",
      "provider",
      "stream",
      "auth",
      "oauth",
    ];
    NAMES[self as usize]
  }
}

impl fmt::Display for ModelsErrorCode {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(self.as_str())
  }
}

#[derive(Debug, Clone)]
pub struct ModelsError {
  pub code: ModelsErrorCode,
  pub message: String,
  pub cause: Option<Thrown>,
}

impl ModelsError {
  #[must_use]
  pub fn new(code: ModelsErrorCode, message: impl Into<String>) -> Self {
    Self {
      code,
      message: message.into(),
      cause: None,
    }
  }

  #[must_use]
  pub fn with_cause(code: ModelsErrorCode, message: impl Into<String>, cause: Thrown) -> Self {
    let message = with_cause_detail(message.into(), &cause);
    Self {
      code,
      message,
      cause: Some(cause),
    }
  }
}

impl fmt::Display for ModelsError {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(&self.message)
  }
}

impl Error for ModelsError {
  fn source(&self) -> Option<&(dyn Error + 'static)> {
    self
      .cause
      .as_deref()
      .map(|cause| cause as &(dyn Error + 'static))
  }
}

fn with_cause_detail(message: String, cause: &Thrown) -> String {
  let formatted = format_thrown_value(cause);
  let detail = super::js::js_trim(&formatted);
  if message.contains(detail) {
    return message;
  }
  format!("{message}: {detail}")
}

#[cfg(test)]
#[path = "models_error_tests.rs"]
mod tests;
