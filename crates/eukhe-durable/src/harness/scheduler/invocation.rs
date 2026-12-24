use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_chord::context::{with_abort_signal, AbortController, AbortSignal, Context};
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::sync::watch;

use crate::session::{DocumentWatch, SessionError, SessionResult};
use crate::types::{ConversationId, TaskId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InvocationMode {
  Run,
  Abort,
}

pub(crate) struct Invocation {
  pub(super) task_id: TaskId,
  pub(super) conversation_id: ConversationId,
  pub(super) mode: InvocationMode,
  pub(super) controller: AbortController,
  pub(super) context: Context,
  watches: Mutex<Vec<(u64, DocumentWatch)>>,
  next_watch: AtomicU64,
  ended: AtomicBool,
  done: watch::Sender<bool>,
}

impl Invocation {
  pub(super) fn new(
    task_id: TaskId,
    conversation_id: ConversationId,
    mode: InvocationMode,
    scheduler_context: &Context,
  ) -> Self {
    let controller = AbortController::new();
    let context = with_abort_signal(&controller.signal(), scheduler_context);
    Self {
      task_id,
      conversation_id,
      mode,
      controller,
      context,
      watches: Mutex::new(Vec::new()),
      next_watch: AtomicU64::new(0),
      ended: AtomicBool::new(false),
      done: watch::channel(false).0,
    }
  }

  pub(super) fn signal(&self) -> AbortSignal {
    self.controller.signal()
  }

  pub(super) fn ended(&self) -> bool {
    self.ended.load(Ordering::SeqCst)
  }

  pub(super) fn mark_ended(&self) -> bool {
    !self.ended.swap(true, Ordering::SeqCst)
  }

  pub(super) fn ended_error(&self) -> SessionError {
    ended_error(self.task_id)
  }

  pub(super) fn check(&self) -> Result<(), SessionError> {
    if self.ended() {
      return Err(self.ended_error());
    }
    Ok(())
  }

  pub(super) fn finish(&self) {
    self.done.send_replace(true);
  }

  pub(super) fn done(&self) -> impl Future<Output = ()> + Send + 'static {
    let mut receiver = self.done.subscribe();
    async move {
      let _ = receiver.wait_for(|done| *done).await;
    }
  }

  pub(super) fn add_watch(&self, watch: DocumentWatch) -> u64 {
    let key = self.next_watch.fetch_add(1, Ordering::Relaxed);
    self.lock_watches().push((key, watch));
    key
  }

  pub(super) fn remove_watch(&self, key: u64) {
    self.lock_watches().retain(|(other, _)| *other != key);
  }

  pub(super) fn stop_watches(&self) {
    let watches: Vec<DocumentWatch> = self
      .lock_watches()
      .iter()
      .map(|(_, watch)| watch.clone())
      .collect();
    for watch in watches {
      drop(watch.stop());
    }
  }

  fn lock_watches(&self) -> std::sync::MutexGuard<'_, Vec<(u64, DocumentWatch)>> {
    self.watches.lock().unwrap_or_else(PoisonError::into_inner)
  }
}

pub(super) fn ended_error(task_id: TaskId) -> SessionError {
  SessionError::error(format!("Task {task_id} invocation has ended"))
}

#[derive(Clone)]
pub(crate) struct InvocationBinding {
  invocation: Arc<Invocation>,
}

impl InvocationBinding {
  pub(super) fn new(invocation: Arc<Invocation>) -> Self {
    Self { invocation }
  }

  #[must_use]
  pub(crate) fn signal(&self) -> AbortSignal {
    self.invocation.signal()
  }

  /// # Errors
  pub(crate) fn check(&self) -> Result<(), SessionError> {
    self.invocation.check()
  }

  pub(crate) fn run<T: Send + 'static>(
    &self,
    cx: &Context,
    operation: impl FnOnce(&Context) -> BoxFuture<'static, SessionResult<T>>,
  ) -> BoxFuture<'static, SessionResult<T>> {
    match self.check() {
      Ok(()) => operation(&with_abort_signal(&self.signal(), cx)),
      Err(error) => futures::future::ready(Err(error)).boxed(),
    }
  }
}
