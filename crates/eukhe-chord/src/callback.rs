use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use futures::FutureExt;

use crate::error::{BoxError, ChordError};

pub enum Outcome {
  Done,
  Failed(ChordError),
  Pending(BoxFuture<'static, Result<(), ChordError>>),
}

impl Outcome {
  pub fn pending<F, E>(future: F) -> Self
  where
    F: Future<Output = Result<(), E>> + Send + 'static,
    E: Into<BoxError>,
  {
    Self::Pending(
      future
        .map(|result| result.map_err(|error| ChordError::from(error.into())))
        .boxed(),
    )
  }

  pub fn failed(error: impl Into<BoxError>) -> Self {
    Self::Failed(ChordError::from(error.into()))
  }
}

impl fmt::Debug for Outcome {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Done => formatter.write_str("Done"),
      Self::Failed(error) => formatter.debug_tuple("Failed").field(error).finish(),
      Self::Pending(_) => formatter.write_str("Pending"),
    }
  }
}

impl From<()> for Outcome {
  fn from((): ()) -> Self {
    Self::Done
  }
}

impl<E: Into<BoxError>> From<Result<(), E>> for Outcome {
  fn from(result: Result<(), E>) -> Self {
    match result {
      Ok(()) => Self::Done,
      Err(error) => Self::failed(error),
    }
  }
}

#[derive(Clone)]
pub struct Disposer {
  dispose: Arc<dyn Fn() + Send + Sync>,
}

impl Disposer {
  pub fn new(dispose: impl Fn() + Send + Sync + 'static) -> Self {
    Self {
      dispose: Arc::new(dispose),
    }
  }

  pub fn once(dispose: impl FnOnce() + Send + 'static) -> Self {
    let slot = Mutex::new(Some(dispose));
    Self::new(move || {
      let dispose = crate::sync::lock(&slot).take();
      if let Some(dispose) = dispose {
        dispose();
      }
    })
  }

  pub fn dispose(&self) {
    (self.dispose)();
  }
}

impl fmt::Debug for Disposer {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str("Disposer")
  }
}

#[derive(Clone)]
pub struct Closer {
  close: Arc<dyn Fn() -> Result<(), ChordError> + Send + Sync>,
}

impl Closer {
  pub fn new(close: impl Fn() -> Result<(), ChordError> + Send + Sync + 'static) -> Self {
    Self {
      close: Arc::new(close),
    }
  }

  /// # Errors
  pub fn close(&self) -> Result<(), ChordError> {
    (self.close)()
  }
}

impl fmt::Debug for Closer {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str("Closer")
  }
}

pub type AsyncCallback = Box<dyn FnOnce() -> Outcome + Send>;

pub(crate) async fn settle(outcome: Outcome) -> Result<(), ChordError> {
  match outcome {
    Outcome::Done => Ok(()),
    Outcome::Failed(error) => Err(error),
    Outcome::Pending(future) => future.await,
  }
}
