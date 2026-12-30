use std::fmt;
use std::sync::Arc;

use crate::callback::Disposer;
use crate::context::Context;
use crate::delta::Op;
use crate::error::{BoxError, ChordError};
use crate::json::JsonValue;
use crate::types::ReplicatedState;

pub(crate) type SourceListener =
  Arc<dyn Fn(&Arc<[Op]>, u64, &Context) -> Result<(), ChordError> + Send + Sync>;

#[derive(Clone, Debug, PartialEq)]
pub struct ReplicatedStateSnapshot {
  pub value: JsonValue,
  pub sequence: u64,
}

pub(crate) trait ReplicatedStateInternals: Send + Sync {
  fn snapshot(&self) -> ReplicatedStateSnapshot;
  fn subscribe(&self, listener: SourceListener) -> Disposer;
}

#[derive(Clone)]
pub struct ReplicatedStateRef {
  pub(crate) internals: Arc<dyn ReplicatedStateInternals>,
  pub(crate) state: Arc<dyn ReplicatedState>,
}

impl ReplicatedStateRef {
  #[must_use]
  pub fn snapshot(&self) -> ReplicatedStateSnapshot {
    self.internals.snapshot()
  }

  pub fn subscribe<F, E>(&self, listener: F) -> Disposer
  where
    F: Fn(&Arc<[Op]>, u64, &Context) -> Result<(), E> + Send + Sync + 'static,
    E: Into<BoxError>,
  {
    self
      .internals
      .subscribe(Arc::new(move |ops, sequence, context| {
        listener(ops, sequence, context).map_err(|error| ChordError::from(error.into()))
      }))
  }
}

impl fmt::Debug for ReplicatedStateRef {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("ReplicatedStateRef")
      .field("snapshot", &self.internals.snapshot())
      .finish_non_exhaustive()
  }
}
