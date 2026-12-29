use std::fmt;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RemoteServiceErrorCode {
  ServiceNotAllowed,
  ServiceNotFound,
  ServiceModeMismatch,
  ServiceMemberNotFound,
  ServiceMemberMismatch,
  ServiceInstanceNotFound,
  ServiceStaleInstance,
  ServiceInvalidValue,
}

pub const REMOTE_SERVICE_ERROR_CODES: [RemoteServiceErrorCode; 8] = [
  RemoteServiceErrorCode::ServiceNotAllowed,
  RemoteServiceErrorCode::ServiceNotFound,
  RemoteServiceErrorCode::ServiceModeMismatch,
  RemoteServiceErrorCode::ServiceMemberNotFound,
  RemoteServiceErrorCode::ServiceMemberMismatch,
  RemoteServiceErrorCode::ServiceInstanceNotFound,
  RemoteServiceErrorCode::ServiceStaleInstance,
  RemoteServiceErrorCode::ServiceInvalidValue,
];

impl RemoteServiceErrorCode {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::ServiceNotAllowed => "service_not_allowed",
      Self::ServiceNotFound => "service_not_found",
      Self::ServiceModeMismatch => "service_mode_mismatch",
      Self::ServiceMemberNotFound => "service_member_not_found",
      Self::ServiceMemberMismatch => "service_member_mismatch",
      Self::ServiceInstanceNotFound => "service_instance_not_found",
      Self::ServiceStaleInstance => "service_stale_instance",
      Self::ServiceInvalidValue => "service_invalid_value",
    }
  }

  #[must_use]
  pub fn parse(value: &str) -> Option<Self> {
    REMOTE_SERVICE_ERROR_CODES
      .into_iter()
      .find(|code| code.as_str() == value)
  }
}

impl fmt::Display for RemoteServiceErrorCode {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(self.as_str())
  }
}

#[must_use]
pub fn is_remote_service_error_code(value: &str) -> bool {
  RemoteServiceErrorCode::parse(value).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct RemoteServiceError {
  code: RemoteServiceErrorCode,
  message: Arc<str>,
}

impl RemoteServiceError {
  pub const NAME: &'static str = "RemoteServiceError";

  #[must_use]
  pub fn new(code: RemoteServiceErrorCode, message: impl Into<Arc<str>>) -> Self {
    Self {
      code,
      message: message.into(),
    }
  }

  #[must_use]
  pub fn code(&self) -> RemoteServiceErrorCode {
    self.code
  }

  #[must_use]
  pub fn message(&self) -> &str {
    &self.message
  }
}
