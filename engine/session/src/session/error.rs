use std::sync::Arc;

use eukhe_chord::context::AbortReason;
use eukhe_chord::delta::TrackerError;
use eukhe_chord::json::JsonError;

use crate::documents::DocumentError;
use crate::errors::{ReadAfterWrite, SessionFailed, StorageError};

#[derive(Clone, Debug, thiserror::Error)]
pub enum SessionError {
  #[error("{0}")]
  Error(Arc<str>),
  #[error("{0}")]
  Type(Arc<str>),
  #[error(transparent)]
  ReadAfterWrite(ReadAfterWrite),
  #[error(transparent)]
  Storage(StorageError),
  #[error(transparent)]
  Document(DocumentError),
  #[error(transparent)]
  Json(Arc<JsonError>),
  #[error(transparent)]
  Tracker(TrackerError),
  #[error(transparent)]
  Failed(SessionFailed),
  #[error("{0}")]
  Aborted(AbortReason),
  #[error(transparent)]
  Other(Arc<dyn std::error::Error + Send + Sync>),
}

impl SessionError {
  #[must_use]
  pub fn error(message: impl Into<Arc<str>>) -> Self {
    Self::Error(message.into())
  }

  #[must_use]
  pub fn type_error(message: impl Into<Arc<str>>) -> Self {
    Self::Type(message.into())
  }

  #[must_use]
  pub fn other(error: impl std::error::Error + Send + Sync + 'static) -> Self {
    Self::Other(Arc::new(error))
  }
}

impl SessionError {
  #[must_use]
  pub fn session_failed(cause: Arc<SessionError>) -> Self {
    Self::Failed(SessionFailed::new(cause))
  }
}

impl From<TrackerError> for SessionError {
  fn from(error: TrackerError) -> Self {
    Self::Tracker(error)
  }
}

impl From<StorageError> for SessionError {
  fn from(error: StorageError) -> Self {
    if let StorageError::Failed(cause) = &error {
      if let Some(failed) = cause.downcast_ref::<SessionFailed>() {
        return Self::Failed(failed.clone());
      }
      if cause
        .downcast_ref::<super::guarded::StorageClosing>()
        .is_some()
      {
        return Self::error("Session is closed");
      }
    }
    Self::Storage(error)
  }
}

impl From<ReadAfterWrite> for SessionError {
  fn from(error: ReadAfterWrite) -> Self {
    Self::ReadAfterWrite(error)
  }
}

impl From<DocumentError> for SessionError {
  fn from(error: DocumentError) -> Self {
    Self::Document(error)
  }
}

impl From<JsonError> for SessionError {
  fn from(error: JsonError) -> Self {
    Self::Json(Arc::new(error))
  }
}

pub type SessionResult<T> = Result<T, SessionError>;
