//! One lazy revision per key. Hydration and observer attachment run on the
//! session line. Commit callbacks run with both registry and mount unlocked.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use crate::harness::util::closed_error;
use crate::session::{
    CommittedStateSource, CommittedWatch, ObservedValue, Ops, Session, SessionError, SessionResult,
};
use crate::types::{CommitPublication, Storage};
use eukhe_chord::context::{without_abort_signal, Context};
use eukhe_chord::{
    replicated_state_from_source, AttachedReplicatedState, ReplicatedStateSourceOptions,
};
use futures::future::{BoxFuture, FutureExt};

/// Hydrate a revision at first attachment and reduce later publications.
/// None skips the publication; empty operations still notify event observers.
pub(super) trait Revision: ObservedValue {
    type Key: Copy + Ord + Send + Sync + 'static;
    type Metadata: Send + 'static;
    fn build(
        session: &Session,
        storage: &dyn Storage,
        id: Self::Key,
        cx: &Context,
    ) -> impl Future<Output = SessionResult<(Self, Self::Metadata)>> + Send;
    fn reduce(
        &self,
        id: Self::Key,
        metadata: &mut Self::Metadata,
        publication: &CommitPublication,
    ) -> Option<(Self, Ops)>;
}

/// Receives each next revision of a mount, and the Session's close.
///
/// Implementations must not block or call Session operations: every method
/// runs synchronously inside the Session's commit or close listener.
pub(super) trait ViewObserver<V>: Send + Sync {
    /// The next revision and the mount's operations that produced it.
    fn advance(&self, _value: &V, _ops: &Ops, _cx: &Context) {}

    /// Every publication, after the mount took it; `ops` are the mount's,
    /// possibly none.
    fn publication(
        &self,
        _before: &V,
        _after: &V,
        _ops: &Ops,
        _publication: &CommitPublication,
        _cx: &Context,
    ) {
    }

    /// The Session began closing; `failure` is set when it failed.
    fn close_session(&self, failure: Option<Arc<SessionError>>);
}

impl<V: ObservedValue> ViewObserver<V> for CommittedStateSource {
    fn advance(&self, value: &V, ops: &Ops, cx: &Context) {
        CommittedStateSource::advance(self, value, Arc::clone(ops), cx.clone());
    }

    fn close_session(&self, _failure: Option<Arc<SessionError>>) {
        CommittedStateSource::close_session(self);
    }
}

impl<V: ObservedValue> ViewObserver<V> for CommittedWatch<V> {
    fn advance(&self, value: &V, ops: &Ops, cx: &Context) {
        CommittedWatch::advance(self, value.clone(), Arc::clone(ops), cx.clone());
    }

    fn close_session(&self, failure: Option<Arc<SessionError>>) {
        CommittedWatch::close_session(self, failure);
    }
}

/// Drops one observer, and the mount with its last observer. Idempotent.
pub(super) type Detach = Arc<dyn Fn() + Send + Sync>;

/// Creates an observer from the current revision, on the Session line:
/// `(value, release, storage)`; `release` detaches it.
type CreateObserver<V, O> = Box<
    dyn FnOnce(
            V,
            Box<dyn FnOnce() + Send>,
            Arc<dyn Storage>,
        ) -> BoxFuture<'static, SessionResult<O>>
        + Send,
>;

type Observer<V> = (u64, Arc<dyn ViewObserver<V>>);

struct Mount<V: Revision> {
    value: V,
    metadata: V::Metadata,
    #[expect(
        clippy::rc_buffer,
        reason = "attach and detach resize in place unless a callback holds a snapshot"
    )]
    observers: Arc<Vec<Observer<V>>>,
}

type SharedMount<V> = Arc<Mutex<Mount<V>>>;

struct ViewsState<V: Revision> {
    mounts: Arc<BTreeMap<V::Key, SharedMount<V>>>,
    closed: bool,
    next_observer: u64,
}

struct Inner<V: Revision> {
    session: Session,
    storage: Arc<dyn Storage>,
    state: Mutex<ViewsState<V>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
pub(super) struct Views<V: Revision> {
    inner: Arc<Inner<V>>,
}

impl<V: Revision> Views<V> {
    pub(super) fn new(session: Session, storage: Arc<dyn Storage>) -> Self {
        Self {
            inner: Arc::new(Inner {
                session,
                storage,
                state: Mutex::new(ViewsState {
                    mounts: Arc::default(),
                    closed: false,
                    next_observer: 0,
                }),
            }),
        }
    }

    /// Observe the Session's commits and close.
    ///
    /// # Errors
    ///
    /// The Session is closed or failed.
    pub(super) fn subscribe(&self) -> SessionResult<()> {
        let weak = Arc::downgrade(&self.inner);
        let commits = self
            .inner
            .session
            .observe_commits(Arc::new(move |publication, cx| {
                if let Some(inner) = weak.upgrade() {
                    inner.publish(publication, cx);
                }
                Ok(())
            }))?;
        // The subscription lives as long as the Session; dropping the handle keeps it.
        drop(commits);
        let weak = Arc::downgrade(&self.inner);
        let close = self.inner.session.subscribe_close(Arc::new(move || {
            if let Some(inner) = weak.upgrade() {
                inner.close();
            }
        }))?;
        drop(close);
        Ok(())
    }

    /// Report an observer's listener failure through the Harness.
    pub(super) fn report(&self, error: SessionError) {
        self.inner.session.report(error);
    }

    /// A disposable read-only Chord state of the view.
    pub(super) fn state(
        &self,
        id: V::Key,
        cx: &Context,
    ) -> BoxFuture<'static, SessionResult<AttachedReplicatedState>> {
        let attached = self.attach(
            id,
            Box::new(|value, release, _storage| {
                async move { Ok(CommittedStateSource::new(&value, release)) }.boxed()
            }),
            cx,
        );
        let reporter = self.inner.session.reporter();
        async move {
            let (source, detach) = attached.await?;
            let options = ReplicatedStateSourceOptions {
                on_error: Some(Arc::new(move |error| reporter(SessionError::other(error)))),
            };
            replicated_state_from_source(&source, options).map_err(|error| {
                detach();
                SessionError::other(error)
            })
        }
        .boxed()
    }

    /// A serialized exact-frame watch of the view; cancelling `cx` stops it.
    pub(super) fn watch(
        &self,
        id: V::Key,
        cx: &Context,
    ) -> BoxFuture<'static, SessionResult<CommittedWatch<V>>> {
        let report = self.inner.session.reporter();
        let attached = self.attach(
            id,
            Box::new(move |value, release, _storage| {
                async move { Ok(CommittedWatch::new(value, release, report, None)) }.boxed()
            }),
            cx,
        );
        let signal = cx.abort_signal();
        async move {
            let (watch, _detach) = attached.await?;
            if let Some(signal) = &signal {
                if let Some(reason) = signal.reason() {
                    watch.cancel();
                    return Err(SessionError::Aborted(reason));
                }
                watch.observe_cancellation(signal)?;
            }
            Ok(watch)
        }
        .boxed()
    }

    /// Register an observer created from the current revision, atomically on
    /// the Session line: it sees every later publication and nothing earlier.
    /// `create` may read committed Storage, still on the line. The returned
    /// detach drops it, and the mount with its last observer.
    pub(super) fn attach<O>(
        &self,
        id: V::Key,
        create: CreateObserver<V, O>,
        cx: &Context,
    ) -> BoxFuture<'static, SessionResult<(O, Detach)>>
    where
        O: ViewObserver<V> + Clone + 'static,
    {
        let inner = Arc::clone(&self.inner);
        let cx = cx.clone();
        self.inner
            .session
            .read_on_line(async move { Inner::attach(&inner, id, create, &cx).await })
            .boxed()
    }
}

impl<V: Revision> Inner<V> {
    fn lock(&self) -> MutexGuard<'_, ViewsState<V>> {
        lock(&self.state)
    }

    async fn attach<O>(
        this: &Arc<Self>,
        id: V::Key,
        create: CreateObserver<V, O>,
        cx: &Context,
    ) -> SessionResult<(O, Detach)>
    where
        O: ViewObserver<V> + Clone + 'static,
    {
        let existing = this.lock().mounts.get(&id).cloned();
        let mount = if let Some(mount) = existing {
            mount
        } else {
            let (value, metadata) = V::build(&this.session, &*this.storage, id, cx).await?;
            Arc::new(Mutex::new(Mount {
                value,
                metadata,
                observers: Arc::default(),
            }))
        };
        let observer_id = {
            let mut state = this.lock();
            state.next_observer += 1;
            state.next_observer
        };
        let detach: Detach = {
            let views = Arc::downgrade(this);
            let mount = Arc::clone(&mount);
            Arc::new(move || detach_observer(&views, id, &mount, observer_id))
        };
        let release = {
            let detach = Arc::clone(&detach);
            Box::new(move || detach()) as Box<dyn FnOnce() + Send>
        };
        let value = lock(&mount).value.clone();
        let observer = create(value, release, Arc::clone(&this.storage)).await?;
        // Close or cancellation may begin while the mount hydrates; register nothing then.
        let mut mounted = lock(&mount);
        {
            let mut state = this.lock();
            if state.closed {
                return Err(closed_error(&this.session));
            }
            if let Some(reason) = cx.abort_signal().and_then(|signal| signal.reason()) {
                return Err(SessionError::Aborted(reason));
            }
            if !state.mounts.contains_key(&id) {
                Arc::make_mut(&mut state.mounts).insert(id, Arc::clone(&mount));
            }
        }
        Arc::make_mut(&mut mounted.observers).push((observer_id, Arc::new(observer.clone())));
        drop(mounted);
        Ok((observer, detach))
    }

    fn publish(&self, publication: &CommitPublication, cx: &Context) {
        // Attach/detach are rare. Snapshot by reference, not a Vec per commit.
        let mounts = Arc::clone(&self.lock().mounts);
        for (&id, mount) in mounts.iter() {
            let (before, after, ops, observers) = {
                let mut mounted = lock(mount);
                let Mount {
                    value,
                    metadata,
                    observers,
                } = &mut *mounted;
                let Some((after, ops)) = value.reduce(id, metadata, publication) else {
                    continue;
                };
                let before = std::mem::replace(value, after.clone());
                (before, after, ops, Arc::clone(observers))
            };
            let frame_cx = without_abort_signal(cx);
            if !ops.is_empty() {
                for (_, observer) in observers.iter() {
                    observer.advance(&after, &ops, &frame_cx);
                }
            }
            for (_, observer) in observers.iter() {
                observer.publication(&before, &after, &ops, publication, &frame_cx);
            }
        }
    }

    fn close(&self) {
        let mounts = {
            let mut state = self.lock();
            state.closed = true;
            std::mem::take(&mut state.mounts)
        };
        for mount in mounts.values() {
            let observers = Arc::clone(&lock(mount).observers);
            for (_, observer) in observers.iter() {
                observer.close_session(self.session.failure());
            }
        }
    }
}

fn detach_observer<V: Revision>(
    views: &Weak<Inner<V>>,
    id: V::Key,
    mount: &SharedMount<V>,
    observer: u64,
) {
    let mut mounted = lock(mount);
    Arc::make_mut(&mut mounted.observers).retain(|(other, _)| *other != observer);
    if !mounted.observers.is_empty() {
        return;
    }
    let Some(views) = views.upgrade() else {
        return;
    };
    let mut state = views.lock();
    if state
        .mounts
        .get(&id)
        .is_some_and(|current| Arc::ptr_eq(current, mount))
    {
        Arc::make_mut(&mut state.mounts).remove(&id);
    }
}
