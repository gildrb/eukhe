//! Per-provider model-request admission (omp2 `AdmissionController`): a
//! provider with a `providerMaxInFlight` limit serves at most that many
//! requests at once. The compiled controller keeps at most
//! `providerMaxQueued` interactive tickets waiting; further acquisitions wait
//! for capacity outside that bounded ticket queue, without sending a model request.
//!
//! Requests come in two classes ([`AdmissionPriority`]). A session's
//! requests are interactive; the chat-memory compactor's are background.
//! Both count against the same limit, and a background request is
//! admitted only while no interactive request of its provider holds or
//! waits for a slot. On a provider with an in-flight limit, an
//! interactive request that comes while background requests hold slots
//! preempts them all: their slots free at once and their holders stop
//! their requests, so a user's turn never waits behind the compactor,
//! even on a server that runs one request at a time. An unlimited
//! provider admits every request at once, so it preempts nothing: running
//! background requests finish (a preemption there would only send them
//! again), and new ones still wait while interactive ones run.
//!
//! The controller and its registry are process-local. Every eukhe session
//! runs in its own worker process, so the daemon supervisor owns the one
//! registry of a daemon and workers reach it through
//! [`ProviderAdmission`]; a run without a daemon uses
//! [`local_admission`], the same semantics in this process.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::num::NonZeroU32;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use eukhe_types::daemon::AdmissionPriority;
use futures::future::BoxFuture;
use futures::FutureExt as _;
use tokio::sync::watch;
use tokio_util::sync::{CancellationToken, WaitForCancellationFuture};

/// `providerMaxQueued` default (omp2 `ai_provider_max_queued`).
pub const DEFAULT_PROVIDER_MAX_QUEUED: u32 = 64;

/// The admission limits of every provider: `providerMaxInFlight` and
/// `providerMaxQueued`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmissionLimits {
  max_in_flight: BTreeMap<String, NonZeroU32>,
  /// The limit of every provider `max_in_flight` does not name; `None`
  /// is unlimited.
  other_providers: Option<NonZeroU32>,
  max_queued: u32,
}

impl Default for AdmissionLimits {
  fn default() -> Self {
    Self {
      max_in_flight: BTreeMap::new(),
      other_providers: None,
      max_queued: DEFAULT_PROVIDER_MAX_QUEUED,
    }
  }
}

/// The in-flight limit a malformed `providerMaxInFlight` entry gives its
/// provider: the tightest one, never "no limit".
pub const MALFORMED_IN_FLIGHT_LIMIT: NonZeroU32 = NonZeroU32::MIN;

impl AdmissionLimits {
  /// Limits from the settings values: a provider mapped to `0` is
  /// unlimited, like an absent one; an absent `max_queued` is the default.
  #[must_use]
  pub fn new(max_in_flight: Option<&BTreeMap<String, u32>>, max_queued: Option<u32>) -> Self {
    Self {
      max_in_flight: max_in_flight
        .into_iter()
        .flatten()
        .filter_map(|(provider, limit)| Some((provider.clone(), NonZeroU32::new(*limit)?)))
        .collect(),
      other_providers: None,
      max_queued: max_queued.unwrap_or(DEFAULT_PROVIDER_MAX_QUEUED),
    }
  }

  /// Limits from the `providerMaxInFlight` value as written, read entry
  /// by entry; the compiled core decides each provider's limit
  /// (`laws/config.bend` `limit_malformed_fails_closed`,
  /// `limit_values`): a whole number is the provider's limit
  /// (`0` unlimited; a count past `u32::MAX` is `u32::MAX`), any other
  /// entry caps its provider at [`MALFORMED_IN_FLIGHT_LIMIT`], a value
  /// that is neither a map nor `null` (unset) caps every provider at it.
  /// The settings load names each malformed value.
  #[must_use]
  pub fn from_setting(max_in_flight: &serde_json::Value, max_queued: Option<u32>) -> Self {
    use eukhe_bend::rules::config::{limits, InFlight, Lim, Val};
    use serde_json::Value;
    // One read of the value's map: the provider names and their limits
    // in the same order (a value that is no map names nothing).
    let (providers, slots): (Vec<&String>, Vec<(u64, Val)>) = match max_in_flight {
      Value::Object(entries) => (
        entries.keys().collect(),
        entries
          .values()
          .zip(0u64..)
          .map(|(entry, place)| {
            let value = entry.as_u64().map_or(Val::Malformed, |n| {
              Val::Num(u32::try_from(n).unwrap_or(u32::MAX))
            });
            (place, value)
          })
          .collect(),
      ),
      Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
        (Vec::new(), Vec::new())
      }
    };
    let in_flight = match max_in_flight {
      Value::Null => InFlight::Unset,
      Value::Object(_) => InFlight::Map(&slots),
      Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => InFlight::NotMap,
    };
    // Every named provider, then one no entry names (the place after
    // the last): its limit is every other provider's.
    let places: Vec<u64> = (0u64..).take(providers.len() + 1).collect();
    let answers = limits(in_flight, &places);
    let limit = |answer: Option<&Lim>| match answer {
      Some(Lim::Unlimited) | None => None,
      Some(Lim::Cap(n)) => Some(NonZeroU32::MIN.saturating_add(n.saturating_sub(1))),
    };
    let mut limits = Self::new(None, max_queued);
    for (provider, answer) in providers.into_iter().zip(&answers) {
      if let Some(cap) = limit(Some(answer)) {
        limits.max_in_flight.insert(provider.clone(), cap);
      }
    }
    limits.other_providers = limit(answers.last());
    limits
  }

  /// The in-flight limit of `provider_id`; `None` is unlimited.
  #[must_use]
  pub fn max_in_flight(&self, provider_id: &str) -> Option<NonZeroU32> {
    self
      .max_in_flight
      .get(provider_id)
      .copied()
      .or(self.other_providers)
  }

  /// How many interactive requests may wait per provider.
  #[must_use]
  pub fn max_queued(&self) -> u32 {
    self.max_queued
  }
}

/// A request found the provider's wait queue full.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
  "provider admission queue is full for {provider_id}: {queue_limit} requests already wait \
     (providerMaxQueued)"
)]
pub struct AdmissionRejected {
  pub provider_id: String,
  pub queue_limit: u32,
}

/// Why a model request was not admitted.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AdmissionError {
  /// A legacy authority rejected saturation instead of awaiting capacity.
  /// Current local and supervisor acquisitions backpressure before this boundary.
  #[error(transparent)]
  QueueFull(#[from] AdmissionRejected),
  /// The admission authority (the daemon supervisor) could not be asked.
  #[error("provider admission for {provider_id} is unavailable: {reason}")]
  Unavailable { provider_id: String, reason: String },
}

/// Local capacity is not provider/account quota, even from a legacy authority.
pub const ADMISSION_CAPACITY_DIAGNOSTIC: &str = "admission_capacity";

pub(crate) fn is_admission_capacity_failure(
  message: &eukhe_types::pi_ai::AssistantMessage,
) -> bool {
  message
    .diagnostics
    .iter()
    .flatten()
    .any(|diagnostic| diagnostic.kind.as_str() == ADMISSION_CAPACITY_DIAGNOSTIC)
}

/// The counters of one provider.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AdmissionSnapshot {
  /// Interactive requests holding a permit.
  pub active: u32,
  /// Interactive requests waiting for one.
  pub waiting: u32,
  /// Background requests holding a permit.
  pub background_active: u32,
  /// Background requests waiting for one.
  pub background_waiting: u32,
}

/// A queue or table length as a counter.
fn count(len: usize) -> u32 {
  u32::try_from(len).unwrap_or(u32::MAX)
}

/// What one op asks of the world once the lock is released: waiters to
/// wake, preemption tokens to cancel.
#[derive(Debug, Default)]
struct Effects {
  wake: Vec<Waker>,
  cancel: Vec<CancellationToken>,
  capacity_changed: bool,
}

impl Effects {
  fn fire(self, capacity: &watch::Sender<()>) {
    self.wake.into_iter().for_each(Waker::wake);
    for token in self.cancel {
      token.cancel();
    }
    if self.capacity_changed {
      capacity.send_replace(());
    }
  }
}

/// One provider's admission: the rule's state in the Bend heap
/// ([`live::Rule`]), the live tickets its last reply gave, and what the
/// rule cannot hold: each slot's preemption token and each waiter's waker.
#[derive(Debug)]
struct ControllerState {
  rule: live::Rule,
  live: live::Live,
  /// The preemption token of each ticket holding a slot, made when its
  /// holder first takes it (an admit or a collect); a preemption cancels
  /// a collected background permit's.
  tokens: HashMap<u64, CancellationToken>,
  /// The waker of each waiter that polled before its grant.
  wakers: HashMap<u64, Waker>,
  /// Acquisitions not yet represented by a bounded interactive ticket.
  pending_interactive: usize,
}

impl ControllerState {
  /// The preemption token of ticket `number`.
  fn token(&mut self, number: u64) -> CancellationToken {
    self.tokens.entry(number).or_default().clone()
  }

  /// Run `op` through the rule and carry out what changed: a waiter
  /// granted a slot is woken, a background grant an interactive request
  /// took back loses its token (the next grant makes another), a
  /// collected background permit that was preempted has its token
  /// cancelled, and an ended ticket leaves the tables.
  fn apply(&mut self, op: live::Op) -> Effects {
    let after = self.rule.step(op);
    let before = std::mem::replace(&mut self.live, after);
    let mut effects = Effects {
      // Limits are not mirrored by Live; an applied limit can enable an offer
      // even when it leaves all existing tickets unchanged.
      capacity_changed: matches!(op, live::Op::Limit(..)),
      ..Effects::default()
    };
    let mut was = before.tickets.iter().peekable();
    for ticket in &self.live.tickets {
      while let Some(ended) = was.next_if(|old| old.number < ticket.number) {
        self.tokens.remove(&ended.number);
        self.wakers.remove(&ended.number);
        effects.capacity_changed = true;
      }
      let prior = was
        .next_if(|old| old.number == ticket.number)
        .map(|old| old.status);
      effects.capacity_changed |= prior != Some(ticket.status);
      match (prior, ticket.status) {
        (Some(live::Status::Queued) | None, live::Status::Granted) => {
          effects.wake.extend(self.wakers.remove(&ticket.number));
        }
        (Some(live::Status::Held), live::Status::Preempted) => {
          effects.cancel.extend(self.tokens.remove(&ticket.number));
        }
        (
          Some(
            live::Status::Queued
            | live::Status::Granted
            | live::Status::Held
            | live::Status::Preempted,
          )
          | None,
          live::Status::Queued
          | live::Status::Granted
          | live::Status::Held
          | live::Status::Preempted,
        ) => {}
      }
    }
    for ended in was {
      self.tokens.remove(&ended.number);
      self.wakers.remove(&ended.number);
      effects.capacity_changed = true;
    }
    effects
  }
}

/// The admission of one provider (omp2 `AdmissionController`): permits
/// held per class, and one wait queue per class. A released permit goes
/// straight to the oldest waiter (FIFO-fair, where omp2 wakes every waiter
/// to race for it), so a stream of new requests can never starve an old
/// one of its class. Lowering the limit below the permits held lets the
/// excess drain; raising it admits waiters at once.
#[derive(Debug)]
pub struct AdmissionController {
  provider_id: String,
  state: Mutex<ControllerState>,
  capacity: watch::Sender<()>,
  offers: offer::Offers,
}

/// The outcome of [`AdmissionController::admit`] that did not fail.
pub enum Admission {
  /// A slot was free.
  Granted(ProviderPermit),
  /// The request waits (await the value).
  Queued(QueuedPermit),
}

impl AdmissionController {
  #[must_use]
  pub fn new(provider_id: impl Into<String>, limits: &AdmissionLimits) -> Arc<Self> {
    let provider_id = provider_id.into();
    let (rule, live) = live::Rule::open(limits.max_in_flight(&provider_id), limits.max_queued());
    Arc::new(Self {
      state: Mutex::new(ControllerState {
        rule,
        live,
        tokens: HashMap::new(),
        wakers: HashMap::new(),
        pending_interactive: 0,
      }),
      provider_id,
      capacity: watch::Sender::new(()),
      offers: offer::Offers::default(),
    })
  }

  fn lock(&self) -> MutexGuard<'_, ControllerState> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Run `op` and carry out its effects once the lock is released.
  fn apply(&self, op: live::Op) {
    let effects = self.lock().apply(op);
    effects.fire(&self.capacity);
  }

  /// Take a permit of class `priority` if a slot is free for it, else
  /// join the class's wait queue. On a provider with an in-flight
  /// limit, an interactive request first preempts every background
  /// permit of the provider.
  ///
  /// # Errors
  ///
  /// [`AdmissionRejected`] when an interactive request finds
  /// `queue_limit` interactive requests waiting.
  pub fn admit(
    self: &Arc<Self>,
    priority: AdmissionPriority,
  ) -> Result<Admission, AdmissionRejected> {
    self.admit_locked(priority, self.lock())
  }

  fn admit_locked(
    self: &Arc<Self>,
    priority: AdmissionPriority,
    mut state: MutexGuard<'_, ControllerState>,
  ) -> Result<Admission, AdmissionRejected> {
    let ticket = state.live.next;
    let effects = state.apply(live::Op::Admit(priority));
    let admission = match state.live.status(ticket) {
      Some(live::Status::Held) => Ok(Admission::Granted(ProviderPermit {
        controller: Arc::clone(self),
        ticket,
        preempted: state.token(ticket),
      })),
      // A new ticket waits, or (never at once) holds a grant its
      // waiter collects on its first poll.
      Some(live::Status::Queued | live::Status::Granted) => Ok(Admission::Queued(QueuedPermit {
        controller: Arc::clone(self),
        ticket,
        collected: false,
      })),
      Some(live::Status::Preempted) | None => Err(AdmissionRejected {
        provider_id: self.provider_id.clone(),
        queue_limit: state.live.queue_limit,
      }),
    };
    drop(state);
    effects.fire(&self.capacity);
    admission
  }

  /// Apply new limits; waiters a raised limit makes room for are granted.
  pub fn set_limits(&self, limits: &AdmissionLimits) {
    self.apply(live::Op::Limit(
      limits.max_in_flight(&self.provider_id),
      limits.max_queued(),
    ));
  }

  /// The current counters.
  #[must_use]
  pub fn snapshot(&self) -> AdmissionSnapshot {
    let state = self.lock();
    AdmissionSnapshot {
      active: count(
        state
          .live
          .count(AdmissionPriority::Interactive, live::TicketCount::Holding),
      ),
      waiting: count(
        state
          .live
          .count(AdmissionPriority::Interactive, live::TicketCount::Waiting),
      ),
      background_active: count(
        state
          .live
          .count(AdmissionPriority::Background, live::TicketCount::Holding),
      ),
      background_waiting: count(
        state
          .live
          .count(AdmissionPriority::Background, live::TicketCount::Waiting),
      ),
    }
  }
}

/// One admitted request; dropping it frees the slot.
#[derive(Debug)]
pub struct ProviderPermit {
  controller: Arc<AdmissionController>,
  ticket: u64,
  preempted: CancellationToken,
}

impl ProviderPermit {
  /// Cancelled once an interactive request preempts this permit (only a
  /// background permit on a provider with an in-flight limit is ever
  /// preempted): its slot is free already, and its request must stop.
  #[must_use]
  pub fn preemption(&self) -> CancellationToken {
    self.preempted.clone()
  }
}

impl Drop for ProviderPermit {
  fn drop(&mut self) {
    self.controller.apply(live::Op::Release(self.ticket));
  }
}

/// A request waiting in a provider's queue; resolves to its permit.
/// Dropping it leaves the queue, and a permit granted but not yet
/// collected goes to the next waiter.
#[derive(Debug)]
pub struct QueuedPermit {
  controller: Arc<AdmissionController>,
  ticket: u64,
  collected: bool,
}

impl ControllerState {
  fn poll_ticket(&mut self, ticket: u64, cx: &Context<'_>) -> Poll<(CancellationToken, Effects)> {
    match self.live.status(ticket) {
      Some(live::Status::Granted) => {
        let effects = self.apply(live::Op::Collect(ticket));
        Poll::Ready((self.token(ticket), effects))
      }
      Some(live::Status::Queued) => {
        self.wakers.insert(ticket, cx.waker().clone());
        Poll::Pending
      }
      // Only a collected permit holds or was preempted; it is not polled again.
      Some(live::Status::Held | live::Status::Preempted) | None => Poll::Pending,
    }
  }
}

impl QueuedPermit {
  fn finish_poll(&mut self, outcome: Poll<(CancellationToken, Effects)>) -> Poll<ProviderPermit> {
    outcome.map(|(preempted, effects)| {
      self.collected = true;
      let permit = ProviderPermit {
        controller: Arc::clone(&self.controller),
        ticket: self.ticket,
        preempted,
      };
      effects.fire(&self.controller.capacity);
      permit
    })
  }

  /// Collection and pending-offer registration share the controller lock.
  fn poll_background(&mut self, cx: &Context<'_>) -> Poll<Option<ProviderPermit>> {
    let outcome = {
      let mut state = self.controller.lock();
      if state.pending_interactive != 0 {
        return Poll::Ready(None);
      }
      state.poll_ticket(self.ticket, cx)
    };
    self.finish_poll(outcome).map(Some)
  }
}

impl Future for QueuedPermit {
  type Output = ProviderPermit;

  fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<ProviderPermit> {
    let this = self.get_mut();
    let outcome = this.controller.lock().poll_ticket(this.ticket, cx);
    this.finish_poll(outcome)
  }
}

impl Drop for QueuedPermit {
  fn drop(&mut self) {
    if !self.collected {
      self.controller.apply(live::Op::Leave(self.ticket));
    }
  }
}

/// The controllers of every provider, created on first use, sharing one
/// set of limits. A provider gets its controller once a request names it,
/// limited or not, so the configured providers bound the table.
#[derive(Debug, Default)]
pub struct AdmissionRegistry {
  controllers: Mutex<HashMap<String, Arc<AdmissionController>>>,
  limits: Mutex<AdmissionLimits>,
}

impl AdmissionRegistry {
  #[must_use]
  pub fn new(limits: AdmissionLimits) -> Self {
    Self {
      controllers: Mutex::new(HashMap::new()),
      limits: Mutex::new(limits),
    }
  }

  /// Apply `limits` to every provider when they changed.
  pub fn apply_limits(&self, limits: &AdmissionLimits) {
    {
      let mut current = self.limits.lock().unwrap_or_else(PoisonError::into_inner);
      if *current == *limits {
        return;
      }
      current.clone_from(limits);
    }
    let controllers: Vec<Arc<AdmissionController>> = self
      .controllers
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .values()
      .cloned()
      .collect();
    for controller in controllers {
      controller.set_limits(limits);
    }
  }

  /// The controller of `provider_id`.
  #[must_use]
  pub fn controller(&self, provider_id: &str) -> Arc<AdmissionController> {
    let mut controllers = self
      .controllers
      .lock()
      .unwrap_or_else(PoisonError::into_inner);
    if let Some(controller) = controllers.get(provider_id) {
      return Arc::clone(controller);
    }
    let limits = self
      .limits
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone();
    let controller = AdmissionController::new(provider_id, &limits);
    controllers.insert(provider_id.to_owned(), Arc::clone(&controller));
    controller
  }

  /// Take a slot of `request.provider_id` in its class under the current limits.
  /// Saturation waits outside the bounded ticket queue; it is not a model failure.
  ///
  /// # Errors
  ///
  /// This in-process registry does not return admission errors. Its result type
  /// matches authorities that can fail when their supervisor is unavailable.
  #[tracing::instrument(
        level = "debug",
        skip_all,
        fields(provider = %request.provider_id, priority = ?request.priority)
    )]
  pub async fn acquire(&self, request: AdmissionRequest) -> Result<ModelPermit, AdmissionError> {
    let permit = self
      .controller(&request.provider_id)
      .acquire(request.priority, request.on_queued)
      .await;
    let preempted = permit.preemption();
    Ok(ModelPermit::preemptible(permit, preempted))
  }
}

/// Called once when a request has to wait for its provider (the roster
/// shows the agent as queued).
pub struct QueuedNotice(Box<dyn FnOnce() + Send>);

impl QueuedNotice {
  #[must_use]
  pub fn new(notify: impl FnOnce() + Send + 'static) -> Self {
    Self(Box::new(notify))
  }

  /// Report that the request waits.
  pub fn notify(self) {
    (self.0)();
  }
}

/// One admitted model request: the provider slot stays taken until this
/// drops, or until the admission preempts it. What holds the slot is the
/// admission's business (a process-local [`ProviderPermit`], or the
/// supervisor connection of a daemon worker).
pub struct ModelPermit {
  _held: Box<dyn Send>,
  preempted: CancellationToken,
}

impl ModelPermit {
  /// A permit holding `held` until it drops, never preempted.
  #[must_use]
  pub fn holding(held: impl Send + 'static) -> Self {
    Self::preemptible(held, CancellationToken::new())
  }

  /// A permit holding `held` until it drops, preempted once `preempted`
  /// is cancelled.
  #[must_use]
  pub fn preemptible(held: impl Send + 'static, preempted: CancellationToken) -> Self {
    Self {
      _held: Box::new(held),
      preempted,
    }
  }

  /// Resolves once an interactive request took the slot back (only a
  /// background permit on a provider with an in-flight limit is ever
  /// preempted): the slot is no longer held, and the request must stop
  /// at once.
  pub fn preempted(&self) -> WaitForCancellationFuture<'_> {
    self.preempted.cancelled()
  }
}

/// One model request asking for admission.
pub struct AdmissionRequest {
  /// The provider the request goes to.
  pub provider_id: String,
  /// The request's class.
  pub priority: AdmissionPriority,
  /// Fired when the request has to wait.
  pub on_queued: QueuedNotice,
}

/// The authority model requests ask before they go out to a provider.
/// Implementations admit at most the provider's `providerMaxInFlight`
/// requests at once across every process they cover (an unlimited
/// provider admits every request at once), preserve FIFO order within each
/// [`AdmissionPriority`], and fire [`QueuedNotice`] once when a request waits.
/// A full bounded ticket queue backpressures the owning acquisition future rather
/// than rejecting the model request. A background request waits while an interactive request
/// of its provider holds or waits for a slot, and on a provider with an
/// in-flight limit its [`ModelPermit`] is preempted (see
/// [`ModelPermit::preempted`]) when one comes. The returned permit frees
/// the slot when dropped, and a dropped `acquire` future gives up its
/// place in the queue. The daemon supervisor owns the registry of a
/// daemon, and its workers implement it over their supervisor link;
/// [`LocalAdmission`] is the in-process authority of a run without a
/// daemon.
pub trait ProviderAdmission: Send + Sync {
  /// Wait for a slot of `request.provider_id`.
  fn acquire(
    &self,
    request: AdmissionRequest,
  ) -> impl Future<Output = Result<ModelPermit, AdmissionError>> + Send;
}

type AcquireFn = Arc<
  dyn Fn(AdmissionRequest) -> BoxFuture<'static, Result<ModelPermit, AdmissionError>> + Send + Sync,
>;

/// A [`ProviderAdmission`] as a session takes it (type-erased).
#[derive(Clone)]
pub struct AdmissionHandle {
  acquire: AcquireFn,
}

impl AdmissionHandle {
  #[must_use]
  pub fn new<A: ProviderAdmission + 'static>(admission: Arc<A>) -> Self {
    Self {
      acquire: Arc::new(move |request| {
        let admission = Arc::clone(&admission);
        async move { admission.acquire(request).await }.boxed()
      }),
    }
  }

  // 1.98/1.99's clippy asks `#[must_use]` here (`must_use_candidate`); 1.100's
  // `double_must_use` rejects it once `BoxFuture` is already `must_use`.
  /// See [`ProviderAdmission::acquire`].
  #[allow(clippy::double_must_use)]
  #[must_use]
  pub fn acquire(
    &self,
    request: AdmissionRequest,
  ) -> BoxFuture<'static, Result<ModelPermit, AdmissionError>> {
    (self.acquire)(request)
  }
}

/// The in-process admission authority: one [`AdmissionRegistry`] for the
/// process, its limits re-applied from the caller's settings on every
/// request.
pub struct LocalAdmission {
  registry: Arc<AdmissionRegistry>,
  limits: Box<dyn Fn() -> AdmissionLimits + Send + Sync>,
}

impl LocalAdmission {
  /// An authority over `registry` reading its limits from `limits`.
  #[must_use]
  pub fn new(
    registry: Arc<AdmissionRegistry>,
    limits: impl Fn() -> AdmissionLimits + Send + Sync + 'static,
  ) -> Self {
    Self {
      registry,
      limits: Box::new(limits),
    }
  }
}

impl ProviderAdmission for LocalAdmission {
  #[tracing::instrument(level = "debug", skip_all, fields(provider = %request.provider_id))]
  async fn acquire(&self, request: AdmissionRequest) -> Result<ModelPermit, AdmissionError> {
    self.registry.apply_limits(&(self.limits)());
    self.registry.acquire(request).await
  }
}

/// The registry every in-process session of this process shares.
static LOCAL_REGISTRY: LazyLock<Arc<AdmissionRegistry>> =
  LazyLock::new(|| Arc::new(AdmissionRegistry::default()));

/// The in-process authority over this process's shared registry.
#[must_use]
pub fn local_admission(
  limits: impl Fn() -> AdmissionLimits + Send + Sync + 'static,
) -> AdmissionHandle {
  AdmissionHandle::new(Arc::new(LocalAdmission::new(
    Arc::clone(&LOCAL_REGISTRY),
    limits,
  )))
}

mod live;
mod offer;

#[cfg(test)]
mod tests;
