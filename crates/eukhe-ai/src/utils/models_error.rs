use std::error::Error;
use std::fmt;

use super::diagnostics::{format_thrown_value, Thrown};

/// What kind of operation failed.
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
  /// The TS code string.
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

/// TS `class ModelsError extends Error` (`name: "ModelsError"`).
#[derive(Debug, Clone)]
pub struct ModelsError {
  pub code: ModelsErrorCode,
  /// The message, already carrying the cause's detail (callers surface the
  /// message only).
  pub message: String,
  pub cause: Option<Thrown>,
}

impl ModelsError {
  /// An error without a cause.
  #[must_use]
  pub fn new(code: ModelsErrorCode, message: impl Into<String>) -> Self {
    Self {
      code,
      message: message.into(),
      cause: None,
    }
  }

  /// An error caused by `cause`; the cause's text is appended to the message
  /// unless the message already contains it.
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

/// Callers surface `error.message` only, so keep the underlying reason in it.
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
