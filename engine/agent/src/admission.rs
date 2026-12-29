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

pub const DEFAULT_PROVIDER_MAX_QUEUED: u32 = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmissionLimits {
  max_in_flight: BTreeMap<String, NonZeroU32>,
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

pub const MALFORMED_IN_FLIGHT_LIMIT: NonZeroU32 = NonZeroU32::MIN;

impl AdmissionLimits {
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

  #[must_use]
  pub fn from_setting(max_in_flight: &serde_json::Value, max_queued: Option<u32>) -> Self {
    use eukhe_bend::rules::config::{limits, InFlight, Lim, Val};
    use serde_json::Value;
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

  #[must_use]
  pub fn max_in_flight(&self, provider_id: &str) -> Option<NonZeroU32> {
    self
      .max_in_flight
      .get(provider_id)
      .copied()
      .or(self.other_providers)
  }

  #[must_use]
  pub fn max_queued(&self) -> u32 {
    self.max_queued
  }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
  "provider admission queue is full for {provider_id}: {queue_limit} requests already wait \
     (providerMaxQueued)"
)]
pub struct AdmissionRejected {
  pub provider_id: String,
  pub queue_limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AdmissionError {
  #[error(transparent)]
  QueueFull(#[from] AdmissionRejected),
  #[error("provider admission for {provider_id} is unavailable: {reason}")]
  Unavailable { provider_id: String, reason: String },
}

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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AdmissionSnapshot {
  pub active: u32,
  pub waiting: u32,
  pub background_active: u32,
  pub background_waiting: u32,
}

fn count(len: usize) -> u32 {
  u32::try_from(len).unwrap_or(u32::MAX)
}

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

#[derive(Debug)]
struct ControllerState {
  rule: live::Rule,
  live: live::Live,
  tokens: HashMap<u64, CancellationToken>,
  wakers: HashMap<u64, Waker>,
  pending_interactive: usize,
}

impl ControllerState {
  fn token(&mut self, number: u64) -> CancellationToken {
    self.tokens.entry(number).or_default().clone()
  }

  fn apply(&mut self, op: live::Op) -> Effects {
    let after = self.rule.step(op);
    let before = std::mem::replace(&mut self.live, after);
    let mut effects = Effects {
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

#[derive(Debug)]
pub struct AdmissionController {
  provider_id: String,
  state: Mutex<ControllerState>,
  capacity: watch::Sender<()>,
  offers: offer::Offers,
}

pub enum Admission {
  Granted(ProviderPermit),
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

  fn apply(&self, op: live::Op) {
    let effects = self.lock().apply(op);
    effects.fire(&self.capacity);
  }

  /// # Errors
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

  pub fn set_limits(&self, limits: &AdmissionLimits) {
    self.apply(live::Op::Limit(
      limits.max_in_flight(&self.provider_id),
      limits.max_queued(),
    ));
  }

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

#[derive(Debug)]
pub struct ProviderPermit {
  controller: Arc<AdmissionController>,
  ticket: u64,
  preempted: CancellationToken,
}

impl ProviderPermit {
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

  /// # Errors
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

pub struct QueuedNotice(Box<dyn FnOnce() + Send>);

impl QueuedNotice {
  #[must_use]
  pub fn new(notify: impl FnOnce() + Send + 'static) -> Self {
    Self(Box::new(notify))
  }

  pub fn notify(self) {
    (self.0)();
  }
}

pub struct ModelPermit {
  _held: Box<dyn Send>,
  preempted: CancellationToken,
}

impl ModelPermit {
  #[must_use]
  pub fn holding(held: impl Send + 'static) -> Self {
    Self::preemptible(held, CancellationToken::new())
  }

  #[must_use]
  pub fn preemptible(held: impl Send + 'static, preempted: CancellationToken) -> Self {
    Self {
      _held: Box::new(held),
      preempted,
    }
  }

  pub fn preempted(&self) -> WaitForCancellationFuture<'_> {
    self.preempted.cancelled()
  }
}

pub struct AdmissionRequest {
  pub provider_id: String,
  pub priority: AdmissionPriority,
  pub on_queued: QueuedNotice,
}

pub trait ProviderAdmission: Send + Sync {
  fn acquire(
    &self,
    request: AdmissionRequest,
  ) -> impl Future<Output = Result<ModelPermit, AdmissionError>> + Send;
}

type AcquireFn = Arc<
  dyn Fn(AdmissionRequest) -> BoxFuture<'static, Result<ModelPermit, AdmissionError>> + Send + Sync,
>;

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

  #[allow(clippy::double_must_use)]
  #[must_use]
  pub fn acquire(
    &self,
    request: AdmissionRequest,
  ) -> BoxFuture<'static, Result<ModelPermit, AdmissionError>> {
    (self.acquire)(request)
  }

  pub(crate) async fn interactive(
    &self,
    provider_id: String,
    on_queued: QueuedNotice,
    limits: &AdmissionLimits,
  ) -> Result<Option<ModelPermit>, AdmissionError> {
    let limited = limits.max_in_flight(&provider_id).is_some();
    let request = AdmissionRequest {
      provider_id,
      priority: AdmissionPriority::Interactive,
      on_queued,
    };
    match self.acquire(request).await {
      Ok(permit) => Ok(Some(permit)),
      Err(error @ AdmissionError::Unavailable { .. }) if !limited => {
        tracing::warn!(%error, "the unlimited provider is running without a slot");
        Ok(None)
      }
      Err(error) => Err(error),
    }
  }
}

pub struct LocalAdmission {
  registry: Arc<AdmissionRegistry>,
  limits: Box<dyn Fn() -> AdmissionLimits + Send + Sync>,
}

impl LocalAdmission {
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

static LOCAL_REGISTRY: LazyLock<Arc<AdmissionRegistry>> =
  LazyLock::new(|| Arc::new(AdmissionRegistry::default()));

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
