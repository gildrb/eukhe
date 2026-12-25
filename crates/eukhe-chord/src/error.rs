use std::error::Error as StdError;
use std::fmt;
use std::sync::Arc;

use crate::delta::{DeltaError, TrackerError};
use crate::services::errors::RemoteServiceError;

pub type BoxError = Box<dyn StdError + Send + Sync + 'static>;

pub type ErrorReporter = Arc<dyn Fn(ChordError) + Send + Sync>;

#[derive(Clone, Debug, thiserror::Error)]
pub enum ChordError {
  #[error("{0}")]
  Error(Arc<str>),
  #[error("{0}")]
  TypeError(Arc<str>),
  #[error(transparent)]
  Aggregate(#[from] AggregateError),
  #[error(transparent)]
  RemoteService(#[from] RemoteServiceError),
  #[error(transparent)]
  Tracker(#[from] TrackerError),
  #[error(transparent)]
  Delta(#[from] DeltaError),
  #[error(transparent)]
  External(Arc<dyn StdError + Send + Sync + 'static>),
}

impl ChordError {
  #[must_use]
  pub fn error(message: impl Into<Arc<str>>) -> Self {
    Self::Error(message.into())
  }

  #[must_use]
  pub fn type_error(message: impl Into<Arc<str>>) -> Self {
    Self::TypeError(message.into())
  }

  #[must_use]
  pub fn from_shared(error: Arc<dyn StdError + Send + Sync + 'static>) -> Self {
    if let Some(chord) = error.downcast_ref::<ChordError>() {
      chord.clone()
    } else {
      Self::External(error)
    }
  }

  pub(crate) fn with_cleanup(self, mut cleanup: Vec<Self>, message: &str) -> Self {
    if cleanup.is_empty() {
      return self;
    }
    cleanup.insert(0, self);
    AggregateError::new(cleanup, message).into()
  }

  #[must_use]
  pub fn remote_service_error(&self) -> Option<&RemoteServiceError> {
    match self {
      Self::RemoteService(error) => Some(error),
      Self::Error(_)
      | Self::TypeError(_)
      | Self::Aggregate(_)
      | Self::Tracker(_)
      | Self::Delta(_)
      | Self::External(_) => None,
    }
  }
}

impl From<BoxError> for ChordError {
  fn from(error: BoxError) -> Self {
    error
      .downcast::<ChordError>()
      .map_or_else(|error| Self::External(Arc::from(error)), |chord| *chord)
  }
}

#[derive(Clone, Debug)]
pub struct AggregateError {
  message: Arc<str>,
  errors: Arc<[ChordError]>,
}

impl AggregateError {
  #[must_use]
  pub fn new(errors: Vec<ChordError>, message: impl Into<Arc<str>>) -> Self {
    Self {
      message: message.into(),
      errors: errors.into(),
    }
  }

  #[must_use]
  pub fn errors(&self) -> &[ChordError] {
    &self.errors
  }

  #[must_use]
  pub fn message(&self) -> &str {
    &self.message
  }
}

impl fmt::Display for AggregateError {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(&self.message)
  }
}

impl StdError for AggregateError {}

pub(crate) fn collected(mut errors: Vec<ChordError>, message: &str) -> Result<(), ChordError> {
  if errors.is_empty() {
    Ok(())
  } else if errors.len() == 1 {
    Err(errors.remove(0))
  } else {
    Err(AggregateError::new(errors, message).into())
  }
}

pub(crate) fn report_uncaught(error: &ChordError) {
  #[cfg(test)]
  if crate::tests::capture_uncaught(error) {
    return;
  }
  tracing::error!(error = %error, "uncaught Chord error");
}

pub(crate) fn uncaught_reporter() -> ErrorReporter {
  Arc::new(|error| report_uncaught(&error))
}
