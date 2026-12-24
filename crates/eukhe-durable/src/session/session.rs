use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use eukhe_chord::context::{
  await_with_context, without_abort_signal, AbortSignal, Context, BACKGROUND_CONTEXT,
};
use eukhe_chord::delta::{track, Op};
use eukhe_chord::json::{JsonObject, JsonValue};
use eukhe_chord::{
  replicated_state_from_source, AttachedReplicatedState, ReplicatedStateSourceOptions,
};
use futures::future::{BoxFuture, FutureExt, Shared};
use tokio::sync::{oneshot, watch};

use crate::documents::{
  materialize_document, resolve_token_address, DocToken, ResolvedAddress, RewindableDocToken,
};
use crate::types::{
  CommitChange, CommitPublication, ConversationRecord, DocumentAddress, DocumentCommitChange,
  DocumentId, DocumentPoint, DocumentRecord, DocumentScope, EntryId, Seq, Storage, StorageWrite,
};

use super::cache::{document_retention, DocumentCache, DocumentCacheSizes, PendingSweep};
use super::error::{SessionError, SessionResult};
use super::guarded::{FailureLatch, GuardedStorage};
use super::observation::{
  terminal_value, CommittedStateSource, CommittedWatch, DocumentWatch, ObservedDocumentValue, Ops,
  RETIREMENT_OPERATIONS,
};
use super::transaction::{
  erase, join, Definition, LoadedDocument, TransactionHost, TransactionScope, Tx,
};

pub type CommitListener = Arc<dyn Fn(&CommitPublication, &Context) + Send + Sync>;

pub type CloseListener = Arc<dyn Fn() + Send + Sync>;

pub type InternalCommitListener =
  Arc<dyn Fn(&CommitPublication, &Context) -> SessionResult<()> + Send + Sync>;

pub type SessionClock = Arc<dyn Fn() -> f64 + Send + Sync>;

pub type DocumentRetentionSource = Arc<dyn Fn() -> Option<f64> + Send + Sync>;

const MAX_TIMER_DELAY: f64 = 2_147_483_647.0;

#[derive(Clone, Debug)]
pub enum SessionEnd {
  Closed,
  Failed { error: Arc<SessionError> },
}

#[derive(Clone, Default)]
pub struct SessionOptions {
  pub now: Option<SessionClock>,
  pub document_retention_ms: Option<f64>,
}

impl std::fmt::Debug for SessionOptions {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("SessionOptions")
      .field("now", &self.now.is_some())
      .field("document_retention_ms", &self.document_retention_ms)
      .finish()
  }
}

pub type DocumentState = AttachedReplicatedState;

pub trait SessionHooks: Send + Sync {
  fn conversation_created(
    &self,
    tx: Tx,
    record: ConversationRecord,
  ) -> BoxFuture<'static, SessionResult<()>>;

  fn before_close(&self) -> BoxFuture<'static, ()>;

  fn report(&self, _error: SessionError) {}
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoSessionHooks;

impl SessionHooks for NoSessionHooks {
  fn conversation_created(
    &self,
    _tx: Tx,
    _record: ConversationRecord,
  ) -> BoxFuture<'static, SessionResult<()>> {
    futures::future::ready(Ok(())).boxed()
  }

  fn before_close(&self) -> BoxFuture<'static, ()> {
    futures::future::ready(()).boxed()
  }
}

#[must_use = "dropping the handle keeps the listener registered"]
pub struct Unsubscribe {
  remove: Box<dyn Fn() -> bool + Send + Sync>,
}

impl Unsubscribe {
  pub(crate) fn new(remove: impl Fn() -> bool + Send + Sync + 'static) -> Self {
    Self {
      remove: Box::new(remove),
    }
  }

  #[expect(
    clippy::must_use_candidate,
    reason = "the TS function returns `Set.delete`'s result, usually ignored"
  )]
  pub fn unsubscribe(&self) -> bool {
    (self.remove)()
  }
}

impl std::fmt::Debug for Unsubscribe {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("Unsubscribe")
      .finish_non_exhaustive()
  }
}

type Closing = Shared<BoxFuture<'static, SessionResult<()>>>;

#[derive(Default)]
struct SessionState {
  cache: DocumentCache,
  commit_listeners: Vec<(u64, CommitListener)>,
  internal_listeners: Vec<(u64, InternalCommitListener)>,
  close_listeners: Vec<(u64, CloseListener)>,
  next_listener: u64,
  tail: Option<oneshot::Receiver<()>>,
  closing: Option<Closing>,
  failure: Option<Arc<SessionError>>,
}

struct SessionInner {
  storage: Arc<dyn Storage>,
  hooks: Arc<dyn SessionHooks>,
  now: SessionClock,
  document_retention_ms: DocumentRetentionSource,
  state: Mutex<SessionState>,
  failed: watch::Sender<Option<Arc<SessionError>>>,
  closed: watch::Sender<Option<SessionEnd>>,
  this: Weak<SessionInner>,
}

#[derive(Clone)]
pub struct Session {
  inner: Arc<SessionInner>,
}

impl std::fmt::Debug for Session {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter.debug_struct("Session").finish_non_exhaustive()
  }
}

#[must_use]
pub fn create_session(storage: Arc<dyn Storage>, options: SessionOptions) -> Session {
  let retention = options.document_retention_ms;
  Session::with_hooks(
    storage,
    Arc::new(NoSessionHooks),
    options.now.unwrap_or_else(|| Arc::new(system_now)),
    Arc::new(move || retention),
  )
}

#[must_use]
pub fn system_now() -> f64 {
  let elapsed = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .unwrap_or_default();
  #[expect(
    clippy::cast_precision_loss,
    reason = "epoch milliseconds stay below 2^53"
  )]
  let millis = elapsed.as_millis() as f64;
  millis
}

fn ready<T: Send + 'static>(result: SessionResult<T>) -> BoxFuture<'static, SessionResult<T>> {
  futures::future::ready(result).boxed()
}

fn lock_poison<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
  #[must_use]
  pub fn new(storage: Arc<dyn Storage>) -> Self {
    Self::with_hooks(
      storage,
      Arc::new(NoSessionHooks),
      Arc::new(system_now),
      Arc::new(|| None),
    )
  }

  #[must_use]
  pub fn with_hooks(
    storage: Arc<dyn Storage>,
    hooks: Arc<dyn SessionHooks>,
    now: SessionClock,
    document_retention_ms: DocumentRetentionSource,
  ) -> Self {
    Self {
      inner: Arc::new_cyclic(|this: &Weak<SessionInner>| {
        let latch: Weak<dyn FailureLatch> = this.clone();
        SessionInner {
          storage: Arc::new(GuardedStorage::new(storage, latch)),
          hooks,
          now,
          document_retention_ms,
          state: Mutex::new(SessionState::default()),
          failed: watch::channel(None).0,
          closed: watch::channel(None).0,
          this: this.clone(),
        }
      }),
    }
  }

  #[must_use]
  pub fn storage(&self) -> &Arc<dyn Storage> {
    &self.inner.storage
  }

  pub fn closed(&self) -> impl Future<Output = SessionEnd> + Send + 'static {
    let mut closed = self.inner.closed.subscribe();
    async move {
      match closed.wait_for(Option::is_some).await {
        Ok(end) => end.clone().unwrap_or(SessionEnd::Closed),
        Err(_) => SessionEnd::Closed,
      }
    }
  }

  #[must_use]
  pub fn failure(&self) -> Option<Arc<SessionError>> {
    self.inner.lock().failure.clone()
  }

  pub fn failed(&self) -> impl Future<Output = SessionError> + Send + 'static {
    let failure = terminal_value(self.inner.failed.subscribe());
    async move { SessionError::session_failed(failure.await) }
  }

  pub fn fail(&self, error: SessionError) {
    self.inner.fail(error);
  }

  pub fn report(&self, error: SessionError) {
    self.inner.hooks.report(error);
  }

  #[must_use]
  pub fn reporter(&self) -> Arc<dyn Fn(SessionError) + Send + Sync> {
    self.inner.reporter()
  }

  /// # Errors
  pub fn assert_usable(&self) -> SessionResult<()> {
    self.inner.usable_state().map(drop)
  }

  pub fn commit<T, F, Fut>(
    &self,
    change: F,
    cx: &Context,
  ) -> impl Future<Output = SessionResult<T>> + Send + 'static
  where
    T: Send + 'static,
    F: FnOnce(Tx) -> Fut + Send + 'static,
    Fut: Future<Output = SessionResult<T>> + Send + 'static,
  {
    self.commit_with(change, cx, TransactionScope::default())
  }

  fn usable<T: Send + 'static>(
    &self,
    build: impl FnOnce() -> BoxFuture<'static, SessionResult<T>>,
  ) -> BoxFuture<'static, SessionResult<T>> {
    if let Err(error) = self.assert_usable() {
      return ready(Err(error));
    }
    build()
  }

  pub fn commit_with<T, F, Fut>(
    &self,
    change: F,
    cx: &Context,
    scope: TransactionScope,
  ) -> impl Future<Output = SessionResult<T>> + Send + 'static
  where
    T: Send + 'static,
    F: FnOnce(Tx) -> Fut + Send + 'static,
    Fut: Future<Output = SessionResult<T>> + Send + 'static,
  {
    let cx = cx.clone();
    self.usable(move || {
      self
        .inner
        .enqueue_healthy(move |inner| inner.run_commit(change, cx, scope))
        .boxed()
    })
  }

  pub fn read_on_line<T, Fut>(
    &self,
    job: Fut,
  ) -> impl Future<Output = SessionResult<T>> + Send + 'static
  where
    T: Send + 'static,
    Fut: Future<Output = SessionResult<T>> + Send + 'static,
  {
    self.usable(move || {
      self
        .inner
        .enqueue_healthy(move |inner| async move {
          let _session = inner;
          job.await
        })
        .boxed()
    })
  }

  /// # Errors
  pub async fn conversation_document_on_line<D: DocToken>(
    &self,
    token: &D,
    conversation_id: D::Locator<'_>,
    cx: &Context,
  ) -> SessionResult<Option<OnLineDocument>> {
    let resolved = resolve_token_address(token, conversation_id);
    let definition = &erase(token);
    let Some(loaded) = self
      .inner
      .load_document(
        definition.clone(),
        resolved.id,
        resolved.address,
        cx.clone(),
      )
      .await?
    else {
      return Ok(None);
    };
    loaded.check_definition(definition)?;
    Ok(Some(OnLineDocument {
      record: loaded.record.clone(),
      version: loaded.value_version,
      value: loaded.value(),
    }))
  }

  pub fn snapshot<D: DocToken>(
    &self,
    token: &D,
    locator: D::Locator<'_>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<JsonObject>>>> {
    let resolved = resolve_token_address(token, locator);
    self.snapshot_at(&erase(token), resolved, cx)
  }

  pub fn document_state<D: DocToken>(
    &self,
    token: &D,
    locator: D::Locator<'_>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<DocumentState>>> {
    let resolved = resolve_token_address(token, locator);
    self.document_state_at(&erase(token), resolved, cx)
  }

  pub fn watch_doc<D: DocToken>(
    &self,
    token: &D,
    locator: D::Locator<'_>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<DocumentWatch>>> {
    let resolved = resolve_token_address(token, locator);
    self.watch_doc_at(&erase(token), resolved, cx)
  }

  pub fn snapshot_as_of<D: RewindableDocToken>(
    &self,
    token: &D,
    locator: D::Locator<'_>,
    at: EntryId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<JsonObject>>>> {
    let resolved = resolve_token_address(token, locator);
    self.snapshot_as_of_at(&erase(token), resolved, at, cx)
  }

  pub(crate) fn snapshot_at(
    &self,
    definition: &Definition,
    resolved: ResolvedAddress,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<JsonObject>>>> {
    self.usable(move || {
      let definition = definition.clone();
      let cached = self
        .inner
        .lock()
        .cache
        .get(&resolved.id)
        .filter(|cached| cached.value_version == definition.version())
        .cloned();
      let loaded = if let Some(cached) = cached {
        self.inner.touch_document(&resolved.id);
        ready(Ok(Some(cached)))
      } else {
        let (definition, cx) = (definition.clone(), cx.clone());
        self
          .inner
          .enqueue_healthy(move |inner| async move {
            inner
              .load_document(definition, resolved.id, resolved.address, cx)
              .await
          })
          .boxed()
      };
      async move {
        let Some(loaded) = loaded.await? else {
          return Ok(None);
        };
        loaded.check_definition(&definition)?;
        Ok(Some(loaded.value()))
      }
      .boxed()
    })
  }

  pub(crate) fn document_state_at(
    &self,
    definition: &Definition,
    resolved: ResolvedAddress,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<DocumentState>>> {
    self.usable(move || {
      self
        .inner
        .observe_document(
          definition,
          resolved,
          cx,
          /*cancellation*/ None,
          |inner, loaded| {
            let (source, detach) = inner.attach_document(loaded, |value, release| {
              CommittedStateSource::new(&value, release)
            })?;
            let reporter = inner.reporter();
            let options = ReplicatedStateSourceOptions {
              on_error: Some(Arc::new(move |error| {
                reporter(SessionError::other(error));
              })),
            };
            replicated_state_from_source(&source, options).map_err(|error| {
              detach();
              SessionError::other(error)
            })
          },
        )
        .boxed()
    })
  }

  pub(crate) fn watch_doc_at(
    &self,
    definition: &Definition,
    resolved: ResolvedAddress,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<DocumentWatch>>> {
    self.usable(move || {
      let signal = cx.abort_signal();
      let watch =
        self
          .inner
          .observe_document(definition, resolved, cx, signal.clone(), |inner, loaded| {
            let report = inner.reporter();
            let (watch, _) = inner.attach_document(loaded, |value, release| {
              CommittedWatch::new(value, release, report, None)
            })?;
            Ok(watch)
          });
      async move {
        let Some(watch) = watch.await? else {
          return Ok(None);
        };
        watch.bind_cancellation(signal.as_ref())?;
        Ok(Some(watch))
      }
      .boxed()
    })
  }

  pub(crate) fn snapshot_as_of_at(
    &self,
    definition: &Definition,
    resolved: ResolvedAddress,
    at: EntryId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<JsonObject>>>> {
    self.usable(move || {
      let DocumentScope::Conversation { conversation_id } = resolved.address.scope else {
        return ready(Err(SessionError::type_error(
          "Session.snapshotAsOf() requires a conversation document",
        )));
      };
      let (definition, cx) = (definition.clone(), cx.clone());
      self
        .inner
        .enqueue_healthy(move |inner| async move {
          let storage = &inner.storage;
          let Some(stored_entry) = storage.entry_in(conversation_id, at, &cx).await? else {
            return Err(SessionError::error(format!(
              "Entry {at} is not visible from conversation {conversation_id}"
            )));
          };
          let address = DocumentAddress {
            scope: DocumentScope::Conversation {
              conversation_id: stored_entry.entry.conversation_id,
            },
            ..resolved.address
          };
          let point = DocumentPoint::At(stored_entry.commit_seq);
          let Some(record) = storage.find_document(&address, point, &cx).await? else {
            return Ok(None);
          };
          let Some(stored) = storage.document(record.id, point, &cx).await? else {
            return Err(SessionError::error(format!(
              "Historical document {} ({}) cannot be read",
              record.id, record.kind
            )));
          };
          Ok(Some(materialize_document(definition.as_ref(), &stored)?))
        })
        .boxed()
    })
  }

  /// # Errors
  pub fn close(&self, cx: &Context) -> impl Future<Output = SessionResult<()>> + Send + 'static {
    self.inner.close(cx)
  }

  /// # Errors
  pub fn subscribe_commits(&self, listener: CommitListener) -> SessionResult<Unsubscribe> {
    self
      .inner
      .subscribe(|state| &mut state.commit_listeners, listener)
  }

  /// # Errors
  pub fn observe_commits(&self, listener: InternalCommitListener) -> SessionResult<Unsubscribe> {
    self
      .inner
      .subscribe(|state| &mut state.internal_listeners, listener)
  }

  /// # Errors
  pub fn subscribe_close(&self, listener: CloseListener) -> SessionResult<Unsubscribe> {
    self
      .inner
      .subscribe(|state| &mut state.close_listeners, listener)
  }

  pub fn unload_documents(&self) -> impl Future<Output = SessionResult<()>> + Send + 'static {
    let inner = Arc::clone(&self.inner);
    self.inner.enqueue(async move {
      inner.lock().cache.unload();
      Ok(())
    })
  }

  #[must_use]
  pub fn document_cache_sizes(&self) -> DocumentCacheSizes {
    self.inner.lock().cache.sizes()
  }
}

#[derive(Clone, Debug)]
pub struct OnLineDocument {
  pub record: DocumentRecord,
  pub version: u64,
  pub value: Arc<JsonObject>,
}

fn check_cancelled(signal: Option<&AbortSignal>) -> SessionResult<()> {
  match signal.and_then(AbortSignal::reason) {
    Some(reason) => Err(SessionError::Aborted(reason)),
    None => Ok(()),
  }
}

trait Observer: Clone + Send + Sync + 'static {
  fn advance_document(&self, value: ObservedDocumentValue, ops: Ops, cx: &Context);
  fn end_session(&self, failure: Option<Arc<SessionError>>);
}

impl Observer for CommittedStateSource {
  fn advance_document(&self, value: ObservedDocumentValue, ops: Ops, cx: &Context) {
    self.advance(&value, ops, without_abort_signal(cx));
  }

  fn end_session(&self, _failure: Option<Arc<SessionError>>) {
    self.close_session();
  }
}

impl Observer for DocumentWatch {
  fn advance_document(&self, value: ObservedDocumentValue, ops: Ops, cx: &Context) {
    self.advance(value, ops, cx.clone());
  }

  fn end_session(&self, failure: Option<Arc<SessionError>>) {
    self.close_session(failure);
  }
}

impl SessionInner {
  fn lock(&self) -> MutexGuard<'_, SessionState> {
    lock_poison(&self.state)
  }

  fn reporter(&self) -> Arc<dyn Fn(SessionError) + Send + Sync> {
    let this = self.this.clone();
    Arc::new(move |error| {
      if let Some(inner) = this.upgrade() {
        inner.hooks.report(error);
      }
    })
  }

  fn arc(&self) -> Arc<SessionInner> {
    self
      .this
      .upgrade()
      .expect("a live Session reference exists while its methods run")
  }

  fn enqueue<T: Send + 'static>(
    &self,
    job: impl Future<Output = SessionResult<T>> + Send + 'static,
  ) -> impl Future<Output = SessionResult<T>> + Send + 'static {
    join(tokio::spawn(self.line_turn(job)))
  }

  fn enqueue_healthy<T, Fut>(
    self: &Arc<Self>,
    job: impl FnOnce(Arc<Self>) -> Fut + Send + 'static,
  ) -> impl Future<Output = SessionResult<T>> + Send + 'static
  where
    T: Send + 'static,
    Fut: Future<Output = SessionResult<T>> + Send + 'static,
  {
    let inner = Arc::clone(self);
    self.enqueue(async move {
      inner.assert_healthy()?;
      job(inner).await
    })
  }

  fn line_turn<T: Send + 'static>(
    &self,
    job: impl Future<Output = SessionResult<T>> + Send + 'static,
  ) -> impl Future<Output = SessionResult<T>> + Send + 'static {
    let (done, next) = oneshot::channel::<()>();
    let previous = self.lock().tail.replace(next);
    async move {
      if let Some(previous) = previous {
        let _ = previous.await;
      }
      let result = job.await;
      drop(done);
      result
    }
  }

  fn usable_state(&self) -> SessionResult<MutexGuard<'_, SessionState>> {
    let state = self.lock();
    Self::healthy(&state)?;
    if state.closing.is_some() {
      return Err(SessionError::error("Session is closed"));
    }
    Ok(state)
  }

  fn assert_healthy(&self) -> SessionResult<()> {
    Self::healthy(&self.lock())
  }

  fn healthy(state: &SessionState) -> SessionResult<()> {
    match &state.failure {
      Some(cause) => Err(SessionError::session_failed(Arc::clone(cause))),
      None => Ok(()),
    }
  }

  fn record_failure(&self, cause: impl FnOnce() -> Arc<SessionError>) -> bool {
    let mut state = self.lock();
    if state.failure.is_some() {
      return false;
    }
    state.failure = Some(cause());
    true
  }

  fn fail(&self, error: SessionError) {
    let error = Arc::new(error);
    if !self.record_failure(|| Arc::clone(&error)) {
      return;
    }
    self.failed.send_replace(Some(Arc::clone(&error)));
    let closing = self.arc().close(&BACKGROUND_CONTEXT);
    tokio::spawn(async move {
      let _ = closing.await;
    });
    self.hooks.report((*error).clone());
  }

  fn close(
    self: &Arc<Self>,
    cx: &Context,
  ) -> impl Future<Output = SessionResult<()>> + Send + 'static {
    let (closing, listeners) = {
      let mut state = self.lock();
      if let Some(closing) = &state.closing {
        (closing.clone(), Vec::new())
      } else {
        let cleanup = without_abort_signal(cx);
        let inner = Arc::clone(self);
        let handle = tokio::spawn(async move {
          inner.hooks.before_close().await;
          let line = Arc::clone(&inner);
          let result = inner
            .line_turn(async move {
              {
                let mut state = line.lock();
                state.commit_listeners.clear();
                state.internal_listeners.clear();
                state.cache.close();
              }
              line.storage.close(&cleanup).await.map_err(|error| {
                let error = SessionError::from(error);
                if line.record_failure(|| Arc::new(error.clone())) {
                  line.failed.send_replace(Some(Arc::new(error.clone())));
                  line.hooks.report(error.clone());
                }
                error
              })
            })
            .await;
          let end = match inner.lock().failure.clone() {
            Some(error) => SessionEnd::Failed { error },
            None => SessionEnd::Closed,
          };
          inner.closed.send_replace(Some(end));
          result
        });
        let closing: Closing = join(handle).boxed().shared();
        state.closing = Some(closing.clone());
        state.cache.stop_sweep();
        let listeners = std::mem::take(&mut state.close_listeners);
        (closing, listeners)
      }
    };
    for (_, listener) in listeners {
      listener();
    }
    let cx = cx.clone();
    async move {
      match await_with_context(closing, &cx).await {
        Ok(result) => result,
        Err(reason) => Err(SessionError::Aborted(reason)),
      }
    }
  }

  fn subscribe<L: 'static>(
    &self,
    listeners: fn(&mut SessionState) -> &mut Vec<(u64, L)>,
    listener: L,
  ) -> SessionResult<Unsubscribe> {
    let mut state = self.usable_state()?;
    Ok(self.register(&mut state, listeners, listener))
  }

  fn register<L: 'static>(
    &self,
    state: &mut SessionState,
    listeners: fn(&mut SessionState) -> &mut Vec<(u64, L)>,
    listener: L,
  ) -> Unsubscribe {
    let id = state.next_listener;
    state.next_listener += 1;
    listeners(state).push((id, listener));
    let this = self.this.clone();
    Unsubscribe::new(move || {
      let Some(inner) = this.upgrade() else {
        return false;
      };
      let mut state = inner.lock();
      let entries = listeners(&mut state);
      let before = entries.len();
      entries.retain(|(other, _)| *other != id);
      entries.len() != before
    })
  }

  async fn run_commit<T, F, Fut>(
    self: Arc<Self>,
    change: F,
    cx: Context,
    scope: TransactionScope,
  ) -> SessionResult<T>
  where
    F: FnOnce(Tx) -> Fut,
    Fut: Future<Output = SessionResult<T>>,
  {
    check_cancelled(cx.abort_signal().as_ref())?;
    let host: Arc<dyn TransactionHost> = Arc::clone(&self) as Arc<dyn TransactionHost>;
    let tx = Tx::new(host, cx.clone(), scope);
    let result = match change(tx.clone())
      .await
      .and_then(|result| self.assert_healthy().map(|()| result))
    {
      Ok(result) => result,
      Err(error) => {
        tx.settle_failure().await;
        self.sweep_documents();
        return Err(error);
      }
    };
    let writes = tx.settle_success().await.inspect_err(|_| {
      self.sweep_documents();
    })?;
    if writes.is_empty() {
      tx.discard();
    } else {
      let seq = self
        .storage
        .commit(&writes, &without_abort_signal(&cx))
        .await
        .inspect_err(|_| {
          tx.discard();
        })?;
      let documents = tx.adopt(seq).inspect_err(|error| {
        self.fail(error.clone());
      })?;
      self.publish(seq, writes, documents, &cx);
    }
    self.sweep_documents();
    Ok(result)
  }

  fn publish(
    &self,
    seq: Seq,
    writes: Vec<StorageWrite>,
    documents: Vec<DocumentCommitChange>,
    cx: &Context,
  ) {
    let (internal, listeners): (Vec<InternalCommitListener>, Vec<CommitListener>) = {
      let state = self.lock();
      if state.commit_listeners.is_empty() && state.internal_listeners.is_empty() {
        return;
      }
      (
        state
          .internal_listeners
          .iter()
          .map(|(_, listener)| Arc::clone(listener))
          .collect(),
        state
          .commit_listeners
          .iter()
          .map(|(_, listener)| Arc::clone(listener))
          .collect(),
      )
    };
    let mut changes: Vec<CommitChange> = writes
      .into_iter()
      .filter_map(|write| match write {
        StorageWrite::Conversation { value } => Some(CommitChange::Conversation(value)),
        StorageWrite::Entry { value } => Some(CommitChange::Entry(Arc::new(value))),
        StorageWrite::Task { value } => Some(CommitChange::Task(value)),
        StorageWrite::Submission { value } => Some(CommitChange::Submission(value)),
        StorageWrite::DocumentCreate { .. }
        | StorageWrite::DocumentCopy { .. }
        | StorageWrite::DocumentChange { .. }
        | StorageWrite::DocumentRetire { .. } => None,
      })
      .collect();
    changes.extend(documents.into_iter().map(CommitChange::Document));
    let publication = CommitPublication { seq, changes };
    for listener in internal {
      if let Err(error) = listener(&publication, cx) {
        self.fail(error);
      }
    }
    for listener in listeners {
      listener(&publication, cx);
    }
  }

  fn observe_document<T: Send + 'static>(
    self: &Arc<Self>,
    definition: &Definition,
    resolved: ResolvedAddress,
    cx: &Context,
    cancellation: Option<AbortSignal>,
    attach: impl FnOnce(&Self, &LoadedDocument) -> SessionResult<T> + Send + 'static,
  ) -> impl Future<Output = SessionResult<Option<T>>> + Send + 'static {
    let (definition, cx) = (definition.clone(), cx.clone());
    self.enqueue_healthy(move |inner| async move {
      check_cancelled(cancellation.as_ref())?;
      let loaded = inner
        .load_document(definition.clone(), resolved.id, resolved.address, cx)
        .await?;
      check_cancelled(cancellation.as_ref())?;
      let Some(loaded) = loaded else {
        return Ok(None);
      };
      loaded.check_definition(&definition)?;
      attach(&inner, &loaded).map(Some)
    })
  }

  fn attach_document<O: Observer>(
    &self,
    loaded: &LoadedDocument,
    create: impl FnOnce(ObservedDocumentValue, Box<dyn FnOnce() + Send>) -> O,
  ) -> SessionResult<(O, Arc<dyn Fn() + Send + Sync>)> {
    let unpin = self.pin_document(&loaded.address_id, loaded.record.id);
    let subscriptions: Arc<Mutex<Vec<Unsubscribe>>> = Arc::default();
    let detach: Arc<dyn Fn() + Send + Sync> = {
      let subscriptions = Arc::clone(&subscriptions);
      let unpin = Arc::clone(&unpin);
      Arc::new(move || {
        let taken = std::mem::take(&mut *lock_poison(&subscriptions));
        for subscription in taken {
          subscription.unsubscribe();
        }
        unpin();
      })
    };
    let release = Arc::clone(&detach);
    let observer = create(Some(loaded.value()), Box::new(move || release()));
    let observed_version = Mutex::new(loaded.value_version);
    let record_id = loaded.record.id;
    let commit: InternalCommitListener = {
      let observer = observer.clone();
      let unpin = Arc::clone(&unpin);
      Arc::new(move |publication, cx| {
        for change in &publication.changes {
          let CommitChange::Document(DocumentCommitChange::Document {
            record,
            version,
            value,
            ops,
            ..
          }) = change
          else {
            continue;
          };
          if record.id != record_id {
            continue;
          }
          let ops = observed_operations(&observed_version, *version, value, ops);
          if ops.is_empty() {
            continue;
          }
          if value.is_none() {
            unpin();
          }
          observer.advance_document(value.clone(), ops, cx);
        }
        Ok(())
      })
    };
    let close: CloseListener = {
      let observer = observer.clone();
      let session = self.this.clone();
      Arc::new(move || {
        let failure = session
          .upgrade()
          .and_then(|inner| inner.lock().failure.clone());
        observer.end_session(failure);
      })
    };
    let mut state = self.usable_state().inspect_err(|_| unpin())?;
    let commit = self.register(&mut state, |s| &mut s.internal_listeners, commit);
    let close = self.register(&mut state, |s| &mut s.close_listeners, close);
    lock_poison(&subscriptions).extend([commit, close]);
    Ok((observer, detach))
  }

  async fn load_document(
    &self,
    definition: Definition,
    address_id: String,
    address: DocumentAddress,
    cx: Context,
  ) -> SessionResult<Option<Arc<LoadedDocument>>> {
    let cached = {
      let mut state = self.lock();
      match state.cache.get(&address_id) {
        Some(cached) if cached.value_version == definition.version() => Some(Arc::clone(cached)),
        Some(_) => {
          state.cache.drop_document(&address_id);
          None
        }
        None => None,
      }
    };
    if let Some(cached) = cached {
      self.touch_document(&address_id);
      return Ok(Some(cached));
    }
    let Some(record) = self
      .storage
      .find_document(&address, DocumentPoint::Current, &cx)
      .await?
    else {
      return Ok(None);
    };
    let Some(stored) = self
      .storage
      .document(record.id, DocumentPoint::Current, &cx)
      .await?
    else {
      return Err(SessionError::error(format!(
        "Current document {} ({}) cannot be read",
        record.id, record.kind
      )));
    };
    let stored_version = stored.version;
    let deltas_since_base = stored.deltas_since_base;
    let stored_record = stored.record.clone();
    let value = materialize_document(definition.as_ref(), &stored)?;
    let loaded = Arc::new(LoadedDocument::new(
      address_id.clone(),
      stored_record,
      stored_version,
      definition.version(),
      deltas_since_base,
      track(JsonValue::Object(value))?,
    ));
    self.lock().cache.insert(Arc::clone(&loaded));
    self.touch_document(&address_id);
    Ok(Some(loaded))
  }

  fn document_retention_ms(&self) -> f64 {
    document_retention((self.document_retention_ms)())
  }

  fn touch_document(&self, address_id: &str) {
    if !self.lock().cache.idle_candidate(address_id) {
      return;
    }
    let retention = self.document_retention_ms();
    let now = (self.now)();
    if self.lock().cache.touch(address_id, now, retention) {
      self.schedule_document_sweep(now, retention);
    }
  }

  fn schedule_document_sweep(&self, now: f64, retention: f64) {
    let mut state = self.lock();
    if state.closing.is_some() {
      return;
    }
    let Some(at) = state.cache.next_sweep_at(retention) else {
      return;
    };
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
      state.cache.stop_sweep();
      return;
    };
    let id = state.cache.next_sweep_id();
    let delay = at - now;
    let timer = (delay > 0.0).then(|| {
      let this = self.this.clone();
      runtime.spawn(async move {
        let delay = delay.min(MAX_TIMER_DELAY);
        tokio::time::sleep(Duration::from_secs_f64(delay / 1000.0)).await;
        if let Some(inner) = this.upgrade() {
          inner.run_document_sweep(id);
        }
      })
    });
    let expired = timer.is_none();
    state.cache.replace_sweep(PendingSweep { at, id, timer });
    if expired {
      drop(state);
      self.run_document_sweep(id);
    }
  }

  fn run_document_sweep(&self, id: u64) {
    let inner = self.arc();
    let job = self.enqueue(async move {
      let closing = {
        let mut state = inner.lock();
        state.cache.finish_sweep(id);
        state.closing.is_some()
      };
      if !closing {
        inner.sweep_documents();
      }
      Ok(())
    });
    drop(job);
  }

  fn sweep_documents(&self) {
    let retention = self.document_retention_ms();
    let now = (self.now)();
    self.lock().cache.expire(now - retention);
    self.schedule_document_sweep(now, retention);
  }

  fn pin_document(&self, address_id: &str, record_id: DocumentId) -> Arc<dyn Fn() + Send + Sync> {
    self.lock().cache.pin(address_id, record_id);
    let session = self.this.clone();
    let address_id = address_id.to_owned();
    let pinned = AtomicBool::new(true);
    Arc::new(move || {
      if !pinned.swap(false, Ordering::SeqCst) {
        return;
      }
      let Some(inner) = session.upgrade() else {
        return;
      };
      let idle = inner.lock().cache.unpin(&address_id, record_id);
      if idle {
        inner.touch_document(&address_id);
      }
    })
  }
}

impl FailureLatch for SessionInner {
  fn failure(&self) -> Option<Arc<SessionError>> {
    self.lock().failure.clone()
  }

  fn fail(&self, error: SessionError) {
    SessionInner::fail(self, error);
  }
}

impl TransactionHost for SessionInner {
  fn storage(&self) -> &Arc<dyn Storage> {
    &self.storage
  }

  fn now(&self) -> f64 {
    (self.now)()
  }

  fn cached(&self, address_id: &str) -> Option<Arc<LoadedDocument>> {
    let cached = self.lock().cache.get(address_id).cloned();
    if cached.is_some() {
      self.touch_document(address_id);
    }
    cached
  }

  fn load(
    &self,
    definition: Definition,
    address_id: String,
    address: DocumentAddress,
    cx: Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<LoadedDocument>>>> {
    let inner = self.arc();
    async move {
      inner
        .load_document(definition, address_id, address, cx)
        .await
    }
    .boxed()
  }

  fn install(&self, document: LoadedDocument) {
    let document = Arc::new(document);
    self.lock().cache.insert(Arc::clone(&document));
    self.touch_document(&document.address_id);
  }

  fn touch(&self, address_id: &str) {
    self.touch_document(address_id);
  }

  fn evict(&self, address_id: &str, record_id: DocumentId) {
    let mut state = self.lock();
    if state
      .cache
      .get(address_id)
      .is_some_and(|cached| cached.record.id == record_id)
    {
      state.cache.drop_document(address_id);
    }
  }

  fn conversation_created(
    &self,
    tx: Tx,
    record: ConversationRecord,
  ) -> BoxFuture<'static, SessionResult<()>> {
    self.hooks.conversation_created(tx, record)
  }
}

fn observed_operations(
  observed: &Mutex<u64>,
  version: Option<u64>,
  value: &ObservedDocumentValue,
  ops: &Ops,
) -> Ops {
  let Some(value) = value else {
    return Arc::clone(&RETIREMENT_OPERATIONS);
  };
  let version = version.expect("a published document value carries its version");
  let mut observed = lock_poison(observed);
  if version == *observed {
    return Arc::clone(ops);
  }
  *observed = version;
  Arc::from(vec![Op::Replace(JsonValue::Object(Arc::clone(value)))])
}
