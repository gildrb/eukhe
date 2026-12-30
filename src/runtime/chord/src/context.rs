use std::any::Any;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};

use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::sync::lock;

pub type AbortReason = Arc<dyn std::error::Error + Send + Sync + 'static>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("This operation was aborted")]
pub struct AbortError;

#[derive(Default)]
struct Followers {
  signals: Vec<Weak<SignalInner>>,
  tokens: Vec<CancellationToken>,
}

struct SignalInner {
  state: watch::Sender<Option<AbortReason>>,
  followers: Mutex<Followers>,
}

impl SignalInner {
  fn new() -> Arc<Self> {
    Arc::new(Self {
      state: watch::Sender::new(None),
      followers: Mutex::new(Followers::default()),
    })
  }

  fn reason(&self) -> Option<AbortReason> {
    self.state.borrow().clone()
  }

  fn abort(&self, reason: &AbortReason) {
    let first = self.state.send_if_modified(|current| {
      if current.is_some() {
        return false;
      }
      *current = Some(reason.clone());
      true
    });
    if !first {
      return;
    }
    let followers = std::mem::take(&mut *lock(&self.followers));
    followers.tokens.iter().for_each(CancellationToken::cancel);
    followers
      .signals
      .iter()
      .filter_map(Weak::upgrade)
      .for_each(|follower| follower.abort(reason));
  }

  fn follow(&self, register: impl FnOnce(&mut Followers), abort: impl FnOnce(&AbortReason)) {
    let mut followers = lock(&self.followers);
    if let Some(reason) = self.reason() {
      drop(followers);
      abort(&reason);
    } else {
      register(&mut followers);
    }
  }
}

#[derive(Clone)]
pub struct AbortSignal {
  inner: Arc<SignalInner>,
}

impl AbortSignal {
  #[must_use]
  pub fn aborted(&self) -> bool {
    self.inner.state.borrow().is_some()
  }

  #[must_use]
  pub fn reason(&self) -> Option<AbortReason> {
    self.inner.reason()
  }

  pub async fn cancelled(&self) -> AbortReason {
    let mut receiver = self.inner.state.subscribe();
    loop {
      if let Some(reason) = receiver.borrow_and_update().clone() {
        return reason;
      }
      if receiver.changed().await.is_err() {
        return Arc::new(AbortError);
      }
    }
  }

  /// # Errors
  pub fn throw_if_aborted(&self) -> Result<(), AbortReason> {
    self.reason().map_or(Ok(()), Err)
  }

  #[must_use]
  pub fn any(signals: &[AbortSignal]) -> AbortSignal {
    let combined = SignalInner::new();
    for signal in signals {
      signal.inner.follow(
        |followers| {
          followers.signals.retain(|weak| weak.strong_count() > 0);
          followers.signals.push(Arc::downgrade(&combined));
        },
        |reason| combined.abort(reason),
      );
      if combined.reason().is_some() {
        break;
      }
    }
    AbortSignal { inner: combined }
  }

  #[must_use]
  pub fn cancellation_token(&self) -> CancellationToken {
    let token = CancellationToken::new();
    self.inner.follow(
      |followers| {
        followers.tokens.retain(|token| !token.is_cancelled());
        followers.tokens.push(token.clone());
      },
      |_| token.cancel(),
    );
    token
  }

  #[must_use]
  pub fn same(&self, other: &AbortSignal) -> bool {
    Arc::ptr_eq(&self.inner, &other.inner)
  }
}

impl fmt::Debug for AbortSignal {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("AbortSignal")
      .field("aborted", &self.aborted())
      .finish()
  }
}

#[derive(Clone, Debug)]
pub struct AbortController {
  signal: AbortSignal,
}

impl Default for AbortController {
  fn default() -> Self {
    Self::new()
  }
}

impl AbortController {
  #[must_use]
  pub fn new() -> Self {
    Self {
      signal: AbortSignal {
        inner: SignalInner::new(),
      },
    }
  }

  #[must_use]
  pub fn signal(&self) -> AbortSignal {
    self.signal.clone()
  }

  pub fn abort(&self, reason: Option<AbortReason>) {
    self
      .signal
      .inner
      .abort(&reason.unwrap_or_else(|| Arc::new(AbortError)));
  }
}

static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

pub struct ContextKey<T> {
  id: u64,
  description: Arc<str>,
  value_type: PhantomData<fn(T) -> T>,
}

impl<T> Clone for ContextKey<T> {
  fn clone(&self) -> Self {
    Self {
      id: self.id,
      description: Arc::clone(&self.description),
      value_type: PhantomData,
    }
  }
}

impl<T> fmt::Debug for ContextKey<T> {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("ContextKey")
      .field("description", &self.description)
      .finish_non_exhaustive()
  }
}

impl<T> ContextKey<T> {
  #[must_use]
  pub fn description(&self) -> &str {
    &self.description
  }
}

#[must_use]
pub fn create_context_key<T>(description: &str) -> ContextKey<T> {
  ContextKey {
    id: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
    description: Arc::from(description),
    value_type: PhantomData,
  }
}

static ABORT_SIGNAL_CONTEXT_KEY: LazyLock<ContextKey<Option<AbortSignal>>> =
  LazyLock::new(|| create_context_key("chord.abortSignal"));

enum ContextNode {
  Empty(&'static str),
  Value {
    parent: Context,
    key: u64,
    description: Arc<str>,
    value: Arc<dyn Any + Send + Sync>,
  },
}

#[derive(Clone)]
pub struct Context {
  node: Arc<ContextNode>,
}

pub static BACKGROUND_CONTEXT: LazyLock<Context> =
  LazyLock::new(|| Context::empty("[Context BACKGROUND_CONTEXT]"));

pub static TODO_CONTEXT: LazyLock<Context> =
  LazyLock::new(|| Context::empty("[Context TODO_CONTEXT]"));

impl Context {
  fn empty(name: &'static str) -> Self {
    Self {
      node: Arc::new(ContextNode::Empty(name)),
    }
  }

  #[must_use]
  pub fn value<T: Clone + Send + Sync + 'static>(&self, key: &ContextKey<T>) -> Option<T> {
    let mut node = &self.node;
    while let ContextNode::Value {
      parent,
      key: id,
      value,
      ..
    } = node.as_ref()
    {
      if *id == key.id {
        return value.downcast_ref::<T>().cloned();
      }
      node = &parent.node;
    }
    None
  }

  #[must_use]
  pub fn abort_signal(&self) -> Option<AbortSignal> {
    self.value(&ABORT_SIGNAL_CONTEXT_KEY).flatten()
  }

  #[must_use]
  pub fn aborted(&self) -> bool {
    self.abort_signal().is_some_and(|signal| signal.aborted())
  }
}

impl fmt::Display for Context {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self.node.as_ref() {
      ContextNode::Empty(name) => formatter.write_str(name),
      ContextNode::Value {
        parent,
        description,
        ..
      } => write!(formatter, "{parent}.WithValue({description})"),
    }
  }
}

impl fmt::Debug for Context {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    fmt::Display::fmt(self, formatter)
  }
}

#[must_use]
pub fn with_context_value<T: Send + Sync + 'static>(
  key: &ContextKey<T>,
  value: T,
  parent: &Context,
) -> Context {
  Context {
    node: Arc::new(ContextNode::Value {
      parent: parent.clone(),
      key: key.id,
      description: Arc::clone(&key.description),
      value: Arc::new(value),
    }),
  }
}

#[must_use]
pub fn with_abort_signal(signal: &AbortSignal, context: &Context) -> Context {
  let combined = context.abort_signal().map_or_else(
    || signal.clone(),
    |parent| AbortSignal::any(&[parent, signal.clone()]),
  );
  with_context_value(&ABORT_SIGNAL_CONTEXT_KEY, Some(combined), context)
}

#[must_use]
pub fn without_abort_signal(context: &Context) -> Context {
  with_context_value(&ABORT_SIGNAL_CONTEXT_KEY, None, context)
}

#[derive(Clone, Debug)]
pub struct CancelContext {
  controller: AbortController,
}

impl CancelContext {
  pub fn cancel(&self, reason: Option<AbortReason>) {
    self.controller.abort(reason);
  }
}

#[must_use]
pub fn with_cancel(context: &Context) -> (Context, CancelContext) {
  let controller = AbortController::new();
  let child = with_abort_signal(&controller.signal(), context);
  (child, CancelContext { controller })
}

/// # Errors
pub async fn await_with_context<F: Future>(
  future: F,
  context: &Context,
) -> Result<F::Output, AbortReason> {
  let Some(signal) = context.abort_signal() else {
    return Ok(future.await);
  };
  if let Some(reason) = signal.reason() {
    return Err(reason);
  }
  tokio::select! {
      biased;
      reason = signal.cancelled() => Err(reason),
      output = future => Ok(output),
  }
}
