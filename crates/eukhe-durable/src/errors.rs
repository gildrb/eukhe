use std::error::Error;
use std::sync::Arc;

use crate::session::SessionError;
use crate::types::ConversationId;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Tx.{method}() cannot read tables after the first table write")]
pub struct ReadAfterWrite {
  pub method: &'static str,
}

impl ReadAfterWrite {
  #[must_use]
  pub fn new(method: &'static str) -> Self {
    Self { method }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct StorageRequestError {
  message: String,
}

impl StorageRequestError {
  pub const NAME: &'static str = "StorageRequestError";

  #[must_use]
  pub fn new(message: impl Into<String>) -> Self {
    Self {
      message: message.into(),
    }
  }

  #[must_use]
  pub fn message(&self) -> &str {
    &self.message
  }
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("Session failed after a storage error; close and reopen it")]
pub struct SessionFailed {
  cause: Arc<SessionError>,
}

impl SessionFailed {
  pub const NAME: &'static str = "SessionFailed";

  #[must_use]
  pub fn new(cause: Arc<SessionError>) -> Self {
    Self { cause }
  }

  #[must_use]
  pub fn cause(&self) -> &Arc<SessionError> {
    &self.cause
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Conversation {conversation_id} is busy")]
pub struct ConversationBusy {
  pub conversation_id: ConversationId,
}

impl ConversationBusy {
  #[must_use]
  pub fn new(conversation_id: ConversationId) -> Self {
    Self { conversation_id }
  }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum StorageError {
  #[error(transparent)]
  Request(#[from] StorageRequestError),
  #[error(transparent)]
  Failed(Arc<dyn Error + Send + Sync + 'static>),
}

impl StorageError {
  #[must_use]
  pub fn failed(error: impl Error + Send + Sync + 'static) -> Self {
    Self::Failed(Arc::new(error))
  }

  #[must_use]
  pub fn request(message: impl Into<String>) -> Self {
    Self::Request(StorageRequestError::new(message))
  }

  #[must_use]
  pub fn is_request(&self) -> bool {
    matches!(self, Self::Request(_))
  }
}
