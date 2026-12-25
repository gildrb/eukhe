use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex, Weak};

use futures::future::{join_all, try_join_all, BoxFuture};

use futures::FutureExt;
use indexmap::IndexMap;

use crate::callback::{Disposer, Outcome};
use crate::context::{await_with_context, Context, BACKGROUND_CONTEXT};
use crate::delta::Op;
use crate::error::{AggregateError, ChordError, ErrorReporter};
use crate::json::JsonValue;
use crate::sync::lock;
use crate::task::{microtask, ready_task, spawn_detached, spawn_eager, Task};
use crate::types::{
  RemoteServiceTransport, ServiceCall, ServiceInstanceAddress, ServiceInstanceSnapshot,
  ServiceMemberSnapshot, ServiceMode, ServiceProviderUpdate, ServiceSubscription,
  ServiceSubscriptionSnapshot, ServiceToken, StateListener,
};

use super::assert_remotable;
use super::dispatch::MethodFuture;
use super::errors::{RemoteServiceError, RemoteServiceErrorCode};
use super::handle::{AccessGuard, ServiceHandle, ServiceSlot, SlotTarget};
use super::instances::{ExistingInstance, InstanceDirectory, InstanceDirectoryEntry, Readiness};
use super::state::{service_delivery_context, ReplicatedStateReplica};

type ActiveCheck = Arc<dyn Fn() -> bool + Send + Sync>;
type Invoke = Arc<dyn Fn(Vec<JsonValue>, &Context) -> MethodFuture + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ServiceMemberKind {
  Method,
  State,
}

impl ServiceMemberKind {
  fn as_str(self) -> &'static str {
    match self {
      Self::Method => "method",
      Self::State => "state",
    }
  }
}

#[derive(Default)]
struct SlotKinds {
  kind: Option<ServiceMemberKind>,
  expected: Option<ServiceMemberKind>,
}

pub(crate) struct MemberSlot {
  service_id: Arc<str>,
  member: Arc<str>,
  invoke: Invoke,
  state: ReplicatedStateReplica,
  is_active: ActiveCheck,
  assert_access: AccessGuard,
  kinds: Mutex<SlotKinds>,
}

impl MemberSlot {
  fn set_description(&self, kind: ServiceMemberKind) -> Result<(), ChordError> {
    let mut kinds = lock(&self.kinds);
    if kinds.kind.is_some_and(|current| current != kind) {
      return Err(ChordError::error(format!(
        "Remote service member {}.{} changed kind",
        self.service_id, self.member
      )));
    }
    kinds.kind = Some(kind);
    if let Some(expected) = kinds.expected.filter(|expected| *expected != kind) {
      return Err(self.kind_mismatch(kind, expected));
    }
    Ok(())
  }

  fn hydrate(&self, sequence: u64, ops: &[Op], context: &Context) -> Result<(), ChordError> {
    self.set_description(ServiceMemberKind::State)?;
    self.state.hydrate(sequence, ops, context)
  }

  fn update(&self, sequence: u64, ops: &[Op], context: &Context) -> Result<(), ChordError> {
    self.set_description(ServiceMemberKind::State)?;
    self.state.update(sequence, ops, context)
  }

  fn clear(&self) {
    self.state.clear();
  }

  fn ensure(&self, kind: ServiceMemberKind) -> Result<(), ChordError> {
    (self.assert_access)()?;
    self.expect(kind)
  }

  pub(crate) fn value(&self) -> Result<Option<JsonValue>, ChordError> {
    self.ensure(ServiceMemberKind::State)?;
    Ok(self.state.current())
  }

  pub(crate) fn subscribe(&self, listener: StateListener) -> Result<Disposer, ChordError> {
    self.ensure(ServiceMemberKind::State)?;
    Ok(self.state.subscribe_listener(listener))
  }

  pub(crate) fn call(
    &self,
    args: Vec<JsonValue>,
    context: &Context,
  ) -> Result<MethodFuture, ChordError> {
    self.ensure(ServiceMemberKind::Method)?;
    if !(self.is_active)() {
      return Ok(futures::future::ready(Err(self.stale_instance().into())).boxed());
    }
    Ok((self.invoke)(args, context))
  }

  fn expect(&self, kind: ServiceMemberKind) -> Result<(), ChordError> {
    let mut kinds = lock(&self.kinds);
    if kinds.expected.is_some_and(|expected| expected != kind) {
      return Err(
        RemoteServiceError::new(
          RemoteServiceErrorCode::ServiceMemberMismatch,
          format!(
            "Remote service member {}.{} was used as two different kinds",
            self.service_id, self.member
          ),
        )
        .into(),
      );
    }
    kinds.expected = Some(kind);
    if let Some(current) = kinds.kind.filter(|current| *current != kind) {
      return Err(self.kind_mismatch(current, kind));
    }
    Ok(())
  }

  fn stale_instance(&self) -> RemoteServiceError {
    RemoteServiceError::new(
      RemoteServiceErrorCode::ServiceStaleInstance,
      format!("Remote service {} binding is closed", self.service_id),
    )
  }

  fn kind_mismatch(&self, described: ServiceMemberKind, used: ServiceMemberKind) -> ChordError {
    RemoteServiceError::new(
      RemoteServiceErrorCode::ServiceMemberMismatch,
      format!(
        "Remote service member {}.{} is {}, not {}",
        self.service_id,
        self.member,
        described.as_str(),
        used.as_str()
      ),
    )
    .into()
  }
}

enum PendingMember<'a> {
  State {
    slot: Arc<MemberSlot>,
    sequence: u64,
    ops: &'a [Op],
  },
  Method {
    slot: Option<Arc<MemberSlot>>,
  },
}

#[derive(Clone)]
pub(crate) struct ServiceFacade {
  inner: Arc<FacadeInner>,
}

struct FacadeInner {
  service_id: Arc<str>,
  address: Option<ServiceInstanceAddress>,
  transport: Arc<dyn RemoteServiceTransport>,
  report: ErrorReporter,
  slots: Mutex<FacadeSlots>,
  is_active: ActiveCheck,
  assert_access: AccessGuard,
}

#[derive(Default)]
struct FacadeSlots {
  slots: IndexMap<String, Arc<MemberSlot>>,
  descriptions: HashMap<String, ServiceMemberKind>,
}

impl ServiceFacade {
  fn new(
    service_id: &str,
    address: Option<ServiceInstanceAddress>,
    transport: Arc<dyn RemoteServiceTransport>,
    is_active: ActiveCheck,
    assert_access: AccessGuard,
    report: ErrorReporter,
  ) -> Self {
    Self {
      inner: Arc::new(FacadeInner {
        service_id: Arc::from(service_id),
        address,
        transport,
        report,
        slots: Mutex::new(FacadeSlots::default()),
        is_active,
        assert_access,
      }),
    }
  }

  pub(crate) fn service_id(&self) -> &str {
    &self.inner.service_id
  }

  pub(crate) fn same(&self, other: &Self) -> bool {
    Arc::ptr_eq(&self.inner, &other.inner)
  }

  pub(crate) fn member(&self, member: &str) -> Arc<MemberSlot> {
    let mut slots = lock(&self.inner.slots);
    self.slot_locked(&mut slots, member)
  }

  fn slot_locked(&self, slots: &mut FacadeSlots, member: &str) -> Arc<MemberSlot> {
    if let Some(slot) = slots.slots.get(member) {
      return Arc::clone(slot);
    }
    let transport = Arc::clone(&self.inner.transport);
    let service_id = Arc::clone(&self.inner.service_id);
    let address = self.inner.address.clone();
    let member_name = member.to_owned();
    let slot = Arc::new(MemberSlot {
      service_id: Arc::clone(&self.inner.service_id),
      member: Arc::from(member),
      invoke: Arc::new(move |args, context| {
        transport.invoke(
          ServiceCall {
            service_id: service_id.to_string(),
            instance: address.clone(),
            member: member_name.clone(),
            args,
          },
          context,
        )
      }),
      state: ReplicatedStateReplica::new(Arc::clone(&self.inner.report)),
      is_active: Arc::clone(&self.inner.is_active),
      assert_access: Arc::clone(&self.inner.assert_access),
      kinds: Mutex::new(SlotKinds {
        kind: slots.descriptions.get(member).copied(),
        expected: None,
      }),
    });
    slots.slots.insert(member.to_owned(), Arc::clone(&slot));
    slot
  }

  fn install(
    &self,
    snapshot: &ServiceInstanceSnapshot,
    context: &Context,
  ) -> Result<(), ChordError> {
    if snapshot.instance != self.inner.address {
      return Err(ChordError::error(
        "Remote service snapshot has the wrong address",
      ));
    }
    let members = snapshot.members.as_slice();
    validate_members(members)?;
    let mut plan = Vec::with_capacity(members.len());
    {
      let mut slots = lock(&self.inner.slots);
      if let Some(unknown) = slots
        .slots
        .keys()
        .find(|name| !members.iter().any(|member| member.name() == name.as_str()))
      {
        return Err(
          RemoteServiceError::new(
            RemoteServiceErrorCode::ServiceMemberNotFound,
            format!(
              "Unknown remote service member {}.{unknown}",
              self.inner.service_id
            ),
          )
          .into(),
        );
      }
      slots.descriptions.clear();
      for member in members {
        let pending = match member {
          ServiceMemberSnapshot::State {
            name,
            sequence,
            ops,
          } => {
            slots
              .descriptions
              .insert(name.clone(), ServiceMemberKind::State);
            PendingMember::State {
              slot: self.slot_locked(&mut slots, name),
              sequence: *sequence,
              ops,
            }
          }
          ServiceMemberSnapshot::Method { name } => {
            slots
              .descriptions
              .insert(name.clone(), ServiceMemberKind::Method);
            PendingMember::Method {
              slot: slots.slots.get(name).cloned(),
            }
          }
        };
        plan.push(pending);
      }
    }
    for pending in plan {
      match pending {
        PendingMember::State {
          slot,
          sequence,
          ops,
        } => slot.hydrate(sequence, ops, context)?,
        PendingMember::Method { slot } => {
          let Some(slot) = slot else {
            continue;
          };
          slot.set_description(ServiceMemberKind::Method)?;
        }
      }
    }
    Ok(())
  }

  fn update(
    &self,
    member: &str,
    sequence: u64,
    ops: &[Op],
    context: &Context,
  ) -> Result<(), ChordError> {
    let slot = {
      let mut slots = lock(&self.inner.slots);
      if slots.descriptions.get(member) != Some(&ServiceMemberKind::State) {
        return Err(ChordError::error(format!(
          "Remote service update targets non-state member {}.{member}",
          self.inner.service_id
        )));
      }
      self.slot_locked(&mut slots, member)
    };
    slot.update(sequence, ops, context)
  }

  fn clear(&self) {
    let slots: Vec<Arc<MemberSlot>> = lock(&self.inner.slots).slots.values().cloned().collect();
    for slot in slots {
      slot.clear();
    }
  }
}

type Subscription = Arc<dyn ServiceSubscription>;

/// One start's install outcome.
enum Install<P> {
  /// The subscription is part of the phase; an older one may need closing.
  Current(P, Option<Subscription>),
  /// The phase moved on; the subscription must be closed.
  Stale(P, Subscription),
}

struct SingletonBinding {
  facade: ServiceFacade,
  state: Mutex<SingletonPhase>,
}

/// A singleton binding's lifecycle.
enum SingletonPhase {
  /// Open at `revision`; no start task and no subscription.
  Unbound { revision: u64 },
  /// Open at `revision`; `task` starts it (or closes the prior subscription).
  Starting { revision: u64, task: Task },
  /// Open at `revision`; `task` attached `subscription` and finishes setup.
  Attaching {
    revision: u64,
    task: Task,
    subscription: Subscription,
  },
  /// Open at `revision`; `subscription` is active.
  Bound {
    revision: u64,
    subscription: Subscription,
  },
  /// Disposed.
  Closed,
}

fn transition_singleton<T>(
  state: &Mutex<SingletonPhase>,
  apply: impl FnOnce(SingletonPhase) -> (SingletonPhase, T),
) -> T {
  let mut guard = lock(state);
  let phase = std::mem::replace(&mut *guard, SingletonPhase::Closed);
  let (next, output) = apply(phase);
  *guard = next;
  output
}

impl SingletonPhase {
  fn revision(&self) -> Option<u64> {
    match self {
      Self::Unbound { revision }
      | Self::Starting { revision, .. }
      | Self::Attaching { revision, .. }
      | Self::Bound { revision, .. } => Some(*revision),
      Self::Closed => None,
    }
  }

  /// Whether this binding still serves handles.
  fn is_active(&self) -> bool {
    match self {
      Self::Unbound { .. }
      | Self::Starting { .. }
      | Self::Attaching { .. }
      | Self::Bound { .. } => true,
      Self::Closed => false,
    }
  }

  /// Whether this start's revision is active and current.
  fn is_current(&self, revision: u64) -> bool {
    match self {
      Self::Unbound { revision: current }
      | Self::Starting {
        revision: current, ..
      }
      | Self::Attaching {
        revision: current, ..
      }
      | Self::Bound {
        revision: current, ..
      } => *current == revision,
      Self::Closed => false,
    }
  }

  /// Begin a rebind to `revision`: take the old subscription to close.
  fn rebind(self, revision: u64) -> (Self, Option<Subscription>) {
    match self {
      Self::Closed => (Self::Closed, None),
      Self::Unbound { .. } | Self::Starting { .. } => (Self::Unbound { revision }, None),
      Self::Attaching { subscription, .. } | Self::Bound { subscription, .. } => {
        (Self::Unbound { revision }, Some(subscription))
      }
    }
  }

  /// Attach the task spawned for `revision`.
  fn attach_task(self, revision: u64, task: Task) -> Self {
    match self {
      Self::Unbound { revision: current } if current == revision => {
        Self::Starting { revision, task }
      }
      other => other,
    }
  }

  /// Install the transport subscription at `revision`.
  fn install(self, revision: u64, subscription: Subscription) -> Install<Self> {
    match self {
      Self::Starting {
        revision: current,
        task,
      } if current == revision => Install::Current(
        Self::Attaching {
          revision,
          task,
          subscription,
        },
        None,
      ),
      Self::Attaching {
        revision: current,
        task,
        subscription: old,
      } if current == revision => Install::Current(
        Self::Attaching {
          revision,
          task,
          subscription,
        },
        Some(old),
      ),
      Self::Bound {
        revision: current,
        subscription: old,
      } if current == revision => Install::Current(
        Self::Bound {
          revision,
          subscription,
        },
        Some(old),
      ),
      Self::Unbound { revision: current } if current == revision => {
        Install::Stale(Self::Unbound { revision: current }, subscription)
      }
      other => Install::Stale(other, subscription),
    }
  }

  /// Setup finished: drop the task and keep the active subscription.
  fn finish_start(self) -> Self {
    match self {
      Self::Attaching {
        revision,
        task: _,
        subscription,
      } => Self::Bound {
        revision,
        subscription,
      },
      other => other,
    }
  }

  /// Dispose: drop the phase and hand back resources to settle.
  fn close(self) -> (Self, Option<Task>, Option<Subscription>) {
    match self {
      Self::Closed | Self::Unbound { .. } => (Self::Closed, None, None),
      Self::Starting { task, .. } => (Self::Closed, Some(task), None),
      Self::Attaching {
        task, subscription, ..
      } => (Self::Closed, Some(task), Some(subscription)),
      Self::Bound { subscription, .. } => (Self::Closed, None, Some(subscription)),
    }
  }

  /// The start task to await, while it is still attached.
  fn task(&self) -> Option<Task> {
    match self {
      Self::Starting { task, .. } | Self::Attaching { task, .. } => Some(task.clone()),
      Self::Unbound { .. } | Self::Bound { .. } | Self::Closed => None,
    }
  }
}

struct KeyedInstance {
  key: String,
  generation: u64,
  facade: ServiceFacade,
  active: Arc<Mutex<bool>>,
}

impl InstanceDirectoryEntry for KeyedInstance {
  fn key(&self) -> &str {
    &self.key
  }

  fn generation(&self) -> u64 {
    self.generation
  }

  fn service(&self) -> SlotTarget {
    SlotTarget::Facade(self.facade.clone())
  }

  fn deactivate(&self) {
    *lock(&self.active) = false;
    self.facade.clear();
  }
}

#[derive(Clone)]
pub struct ServiceObserver {
  handler: Arc<dyn Fn(ServiceHandle, Context) -> Outcome + Send + Sync>,
}

impl ServiceObserver {
  pub fn new<F, R>(handler: F) -> Self
  where
    F: Fn(ServiceHandle, Context) -> R + Send + Sync + 'static,
    R: Into<Outcome>,
  {
    Self {
      handler: Arc::new(move |service, context| handler(service, context).into()),
    }
  }

  pub(crate) fn call(&self, service: ServiceHandle, context: Context) -> Outcome {
    (self.handler)(service, context)
  }
}

#[derive(Default)]
pub(crate) struct Observation {
  stopped: Arc<Mutex<bool>>,
}

impl Observation {
  pub(crate) fn guard(
    &self,
    service: &ServiceToken,
    assert_access: AccessGuard,
    handler: ServiceObserver,
    closed: fn(&str) -> ChordError,
  ) -> impl Fn(SlotTarget, Context) -> Outcome + Send + Sync + 'static {
    let service = service.clone();
    let stopped = Arc::clone(&self.stopped);
    move |target, context| {
      let slot = ServiceSlot::new(&service);
      slot.bind(target);
      let assert_access = Arc::clone(&assert_access);
      let stopped = Arc::clone(&stopped);
      let guard_context = context.clone();
      let service = service.clone();
      let view = slot.view(Arc::new(move || {
        assert_access()?;
        if *lock(&stopped) || guard_context.aborted() {
          return Err(closed(service.id()));
        }
        Ok(())
      }));
      handler.call(ServiceHandle::view(view), context)
    }
  }

  pub(crate) fn disposer(self, unsubscribe: impl Fn() + Send + Sync + 'static) -> Disposer {
    Disposer::new(move || {
      if !std::mem::replace(&mut *lock(&self.stopped), true) {
        unsubscribe();
      }
    })
  }
}

struct KeyedBinding {
  service: ServiceToken,
  transport: Arc<dyn RemoteServiceTransport>,
  report: ErrorReporter,
  assert_access: AccessGuard,
  owner: Weak<BindingInner>,
  instances: InstanceDirectory<KeyedInstance>,
  state: Mutex<KeyedPhase>,
}

/// A keyed binding's lifecycle.
enum KeyedPhase {
  /// Open, unbound at `revision`.
  Unbound { revision: u64 },
  /// Open, bound at `revision`, with no start task or subscription.
  BoundIdle { revision: u64 },
  /// Open, bound at `revision`, starting with `task`.
  Starting { revision: u64, task: Task },
  /// Open, bound at `revision`; `task` attached `subscription` and finishes setup.
  Attaching {
    revision: u64,
    task: Task,
    subscription: Subscription,
  },
  /// Open, bound at `revision`; `subscription` is active.
  Bound {
    revision: u64,
    subscription: Subscription,
  },
  /// Closed.
  Closed,
}

fn transition_keyed<T>(
  state: &Mutex<KeyedPhase>,
  apply: impl FnOnce(KeyedPhase) -> (KeyedPhase, T),
) -> T {
  let mut guard = lock(state);
  let phase = std::mem::replace(&mut *guard, KeyedPhase::Closed);
  let (next, output) = apply(phase);
  *guard = next;
  output
}

impl KeyedPhase {
  fn revision(&self) -> Option<u64> {
    match self {
      Self::Unbound { revision }
      | Self::BoundIdle { revision }
      | Self::Starting { revision, .. }
      | Self::Attaching { revision, .. }
      | Self::Bound { revision, .. } => Some(*revision),
      Self::Closed => None,
    }
  }

  fn is_open(&self) -> bool {
    match self {
      Self::Unbound { .. }
      | Self::BoundIdle { .. }
      | Self::Starting { .. }
      | Self::Attaching { .. }
      | Self::Bound { .. } => true,
      Self::Closed => false,
    }
  }

  /// Whether this binding is open, at `revision`, and bound as `bound`.
  fn is_current(&self, revision: u64, bound: bool) -> bool {
    match self {
      Self::Closed => false,
      Self::Unbound { revision: current } => !bound && *current == revision,
      Self::BoundIdle { revision: current }
      | Self::Starting {
        revision: current, ..
      }
      | Self::Attaching {
        revision: current, ..
      }
      | Self::Bound {
        revision: current, ..
      } => bound && *current == revision,
    }
  }

  /// Whether a new start should begin, and at which revision.
  fn idle_start(&self) -> Option<u64> {
    match self {
      Self::BoundIdle { revision } => Some(*revision),
      Self::Unbound { .. }
      | Self::Starting { .. }
      | Self::Attaching { .. }
      | Self::Bound { .. }
      | Self::Closed => None,
    }
  }

  /// Rebind to `bound` at `revision`: take the old resources to settle.
  fn rebind(self, bound: bool, revision: u64) -> (Self, Option<Task>, Option<Subscription>) {
    let next = if bound {
      Self::BoundIdle { revision }
    } else {
      Self::Unbound { revision }
    };
    match self {
      Self::Closed => (Self::Closed, None, None),
      Self::Unbound { .. } | Self::BoundIdle { .. } => (next, None, None),
      Self::Starting { task, .. } => (next, Some(task), None),
      Self::Attaching {
        task, subscription, ..
      } => (next, Some(task), Some(subscription)),
      Self::Bound { subscription, .. } => (next, None, Some(subscription)),
    }
  }

  /// Attach the task spawned for `revision`.
  fn attach_task(self, revision: u64, task: Task) -> Self {
    match self {
      Self::BoundIdle { revision: current } if current == revision => {
        Self::Starting { revision, task }
      }
      Self::Starting {
        revision: current, ..
      } if current == revision => Self::Starting { revision, task },
      other => other,
    }
  }

  /// Install the transport subscription at `revision`.
  fn install(self, revision: u64, subscription: Subscription) -> Install<Self> {
    match self {
      Self::Starting {
        revision: current,
        task,
      } if current == revision => Install::Current(
        Self::Attaching {
          revision,
          task,
          subscription,
        },
        None,
      ),
      Self::Attaching {
        revision: current,
        task,
        subscription: old,
      } if current == revision => Install::Current(
        Self::Attaching {
          revision,
          task,
          subscription,
        },
        Some(old),
      ),
      Self::Bound {
        revision: current,
        subscription: old,
      } if current == revision => Install::Current(
        Self::Bound {
          revision,
          subscription,
        },
        Some(old),
      ),
      Self::BoundIdle { revision: current } if current == revision => Install::Current(
        Self::Bound {
          revision,
          subscription,
        },
        None,
      ),
      other => Install::Stale(other, subscription),
    }
  }

  /// Setup finished: drop the task and keep the active subscription.
  fn finish_start(self) -> Self {
    match self {
      Self::Attaching {
        revision,
        task: _,
        subscription,
      } => Self::Bound {
        revision,
        subscription,
      },
      other => other,
    }
  }

  /// Close: drop the phase and hand back resources to settle.
  fn close(self) -> (Self, Option<Task>, Option<Subscription>) {
    match self {
      Self::Closed | Self::Unbound { .. } | Self::BoundIdle { .. } => (Self::Closed, None, None),
      Self::Starting { task, .. } => (Self::Closed, Some(task), None),
      Self::Attaching {
        task, subscription, ..
      } => (Self::Closed, Some(task), Some(subscription)),
      Self::Bound { subscription, .. } => (Self::Closed, None, Some(subscription)),
    }
  }

  /// The start task to await, while it is still attached.
  fn task(&self) -> Option<Task> {
    match self {
      Self::Starting { task, .. } | Self::Attaching { task, .. } => Some(task.clone()),
      Self::Unbound { .. } | Self::BoundIdle { .. } | Self::Bound { .. } | Self::Closed => None,
    }
  }
}

impl KeyedBinding {
  fn instance_at(&self, address: &ServiceInstanceAddress) -> Option<Arc<KeyedInstance>> {
    self
      .instances
      .get(&address.key)
      .filter(|instance| instance.generation == address.generation)
  }

  fn observe(self: &Arc<Self>, handler: ServiceObserver) -> Result<Disposer, ChordError> {
    if !lock(&self.state).is_open() {
      return Err(ChordError::error("Remote keyed service binding is closed"));
    }
    let observation = Observation::default();
    let wrapper = observation.guard(
      &self.service,
      Arc::clone(&self.assert_access),
      handler,
      |id| {
        RemoteServiceError::new(
          RemoteServiceErrorCode::ServiceStaleInstance,
          format!("Remote service {id} observation is closed"),
        )
        .into()
      },
    );
    let stop = self.instances.observe(Arc::new(wrapper))?;
    let start = lock(&self.state).idle_start();
    if let Some(revision) = start {
      let starting = spawn_eager(Arc::clone(self).start(revision));
      transition_keyed(&self.state, |phase| {
        (phase.attach_task(revision, starting.clone()), ())
      });
      let binding = Arc::downgrade(self);
      spawn_detached(async move {
        if let Err(error) = starting.await {
          if let Some(binding) = binding.upgrade() {
            let current = {
              let state = lock(&binding.state);
              state.is_current(revision, true)
            };
            if current {
              (binding.report)(error);
            }
          }
        }
      });
    }
    let binding = Arc::downgrade(self);
    Ok(observation.disposer(move || {
      stop.dispose();
      if let Some(binding) = binding.upgrade() {
        if binding.instances.observer_count() == 0 {
          binding.release();
        }
      }
    }))
  }

  fn release(self: Arc<Self>) {
    let Some(inner) = self.owner.upgrade() else {
      return;
    };
    {
      let mut state = lock(&inner.state);
      let current = state
        .keyed
        .get(self.service.id())
        .is_some_and(|candidate| Arc::ptr_eq(candidate, &self));
      if !current {
        return;
      }
      state.keyed.shift_remove(self.service.id());
      state.readiness_revision += 1;
    }
    let report = Arc::clone(&inner.report);
    spawn_detached(async move {
      if let Err(error) = self.close(BACKGROUND_CONTEXT.clone()).await {
        report(error);
      }
    });
  }

  async fn rebind(self: Arc<Self>, bound: bool, context: Context) -> Result<(), ChordError> {
    let (starting, subscription, revision) =
      transition_keyed(&self.state, |phase| match phase.revision() {
        None => (KeyedPhase::Closed, (None, None, None)),
        Some(current) => {
          let revision = current + 1;
          let (next, task, subscription) = phase.rebind(bound, revision);
          (next, (task, subscription, Some(revision)))
        }
      });
    let Some(revision) = revision else {
      return Ok(());
    };
    self
      .reset(&context, WaitForStarting::No, starting, subscription)
      .await?;
    {
      let state = lock(&self.state);
      if !state.is_current(revision, bound) {
        return Ok(());
      }
    }
    if bound && self.instances.observer_count() > 0 {
      let starting = spawn_eager(Arc::clone(&self).start(revision));
      transition_keyed(&self.state, |phase| {
        (phase.attach_task(revision, starting.clone()), ())
      });
      starting.await?;
    }
    Ok(())
  }

  fn ready(&self) -> Task {
    lock(&self.state)
      .task()
      .unwrap_or_else(|| ready_task(Ok(())))
  }

  async fn close(self: Arc<Self>, context: Context) -> Result<(), ChordError> {
    let Some((starting, subscription)) = transition_keyed(&self.state, |phase| match phase {
      KeyedPhase::Closed => (KeyedPhase::Closed, None),
      open => {
        let (next, task, subscription) = open.close();
        (next, Some((task, subscription)))
      }
    }) else {
      return Ok(());
    };
    self
      .reset(&context, WaitForStarting::Yes, starting, subscription)
      .await?;
    self.instances.dispose();
    Ok(())
  }

  async fn reset(
    &self,
    context: &Context,
    wait: WaitForStarting,
    starting: Option<Task>,
    subscription: Option<Subscription>,
  ) -> Result<(), ChordError> {
    self.instances.reset();
    let starting = async move {
      if let (WaitForStarting::Yes, Some(starting)) = (wait, starting) {
        drop(starting.await);
      }
      Ok::<(), ChordError>(())
    };
    let closing = async {
      if let Some(subscription) = subscription {
        subscription.close(context).await
      } else {
        Ok(())
      }
    };
    let (started, closed) = futures::join!(starting, closing);
    started.and(closed)
  }

  async fn start(self: Arc<Self>, revision: u64) -> Result<(), ChordError> {
    let listener_binding = Arc::downgrade(&self);
    let subscription: Arc<dyn ServiceSubscription> = Arc::from(
      self
        .transport
        .subscribe(
          self.service.id(),
          ServiceMode::Keyed,
          Arc::new(move |update, context| {
            if let Some(binding) = listener_binding.upgrade() {
              if lock(&binding.state).revision() == Some(revision) {
                binding.update(update, context);
              }
            }
            Ok(())
          }),
          &BACKGROUND_CONTEXT,
        )
        .await?,
    );
    microtask().await;
    let stale = {
      let state = lock(&self.state);
      !state.is_current(revision, true)
    };
    if stale {
      return subscription.close(&BACKGROUND_CONTEXT).await;
    }
    if !install_keyed(&self.state, revision, &subscription) {
      return subscription.close(&BACKGROUND_CONTEXT).await;
    }
    let snapshot = subscription.snapshot();
    if !snapshot_matches(snapshot, self.service.id(), ServiceMode::Keyed) {
      return Err(ChordError::error(format!(
        "Remote service {} returned the wrong keyed snapshot",
        self.service.id()
      )));
    }
    for instance in &snapshot.instances {
      self.spawn(instance, &service_delivery_context())?;
    }
    subscription.activate()?;
    self.instances.ready()?;
    transition_keyed(&self.state, |phase| (phase.finish_start(), ()));
    Ok(())
  }

  fn update(self: &Arc<Self>, update: ServiceProviderUpdate, context: &Context) {
    if !lock(&self.state).is_open() {
      return;
    }
    if let Err(error) = self.apply(update, context) {
      (self.report)(error);
    }
  }

  fn apply(
    self: &Arc<Self>,
    update: ServiceProviderUpdate,
    context: &Context,
  ) -> Result<(), ChordError> {
    match update {
      ServiceProviderUpdate::Reset { snapshot } => {
        let generations =
          validate_reset_snapshot(&snapshot, self.service.id(), ServiceMode::Keyed)?;
        for instance in self.instances.values() {
          if generations.get(instance.key.as_str()) != Some(&instance.generation) {
            self.instances.remove(&instance);
          }
        }
        for instance_snapshot in &snapshot.instances {
          let Some(address) = &instance_snapshot.instance else {
            continue;
          };
          if let Some(instance) = self.instances.get(&address.key) {
            instance.facade.install(instance_snapshot, context)?;
          } else {
            self.spawn(instance_snapshot, context)?;
          }
        }
        Ok(())
      }
      ServiceProviderUpdate::Unavailable | ServiceProviderUpdate::Replaced { .. } => Err(
        ChordError::error("Keyed service received a singleton lifecycle update"),
      ),
      ServiceProviderUpdate::Spawned { instance } => self.spawn(&instance, context),
      ServiceProviderUpdate::Closed { instance: address } => {
        if let Some(instance) = self.instance_at(&address) {
          self.instances.remove(&instance);
        }
        Ok(())
      }
      ServiceProviderUpdate::State {
        instance,
        member,
        sequence,
        ops,
      } => {
        let Some(address) = instance else {
          return Err(ChordError::error(
            "Keyed state update has no instance address",
          ));
        };
        if let Some(instance) = self.instance_at(&address) {
          instance.facade.update(&member, sequence, &ops, context)
        } else {
          Ok(())
        }
      }
    }
  }

  fn spawn(
    self: &Arc<Self>,
    snapshot: &ServiceInstanceSnapshot,
    context: &Context,
  ) -> Result<(), ChordError> {
    let Some(address) = snapshot.instance.clone() else {
      return Err(ChordError::error(
        "Keyed service instance snapshot has no address",
      ));
    };
    let active = Arc::new(Mutex::new(true));
    let binding = Arc::downgrade(self);
    let instance_active = Arc::clone(&active);
    let facade = ServiceFacade::new(
      self.service.id(),
      Some(address.clone()),
      Arc::clone(&self.transport),
      Arc::new(move || {
        *lock(&instance_active)
          && binding
            .upgrade()
            .is_some_and(|binding| lock(&binding.state).is_open())
      }),
      Arc::clone(&self.assert_access),
      Arc::clone(&self.report),
    );
    facade.install(snapshot, context)?;
    self.instances.insert(
      &Arc::new(KeyedInstance {
        key: address.key,
        generation: address.generation,
        facade,
        active,
      }),
      ExistingInstance::Replace,
    )
  }
}

#[derive(Clone, Copy)]
enum WaitForStarting {
  Yes,
  No,
}

#[derive(Clone)]
pub struct RemoteServiceBindingOptions {
  pub services: Vec<String>,
  pub transport: Arc<dyn RemoteServiceTransport>,
  pub bound: bool,
  pub on_error: Option<ErrorReporter>,
  pub assert_access: Option<AccessGuard>,
}

impl RemoteServiceBindingOptions {
  #[must_use]
  pub fn new(services: Vec<String>, transport: Arc<dyn RemoteServiceTransport>) -> Self {
    Self {
      services,
      transport,
      bound: true,
      on_error: None,
      assert_access: None,
    }
  }
}

pub trait RemoteServices: Send + Sync {
  /// # Errors
  fn use_service(&self, service: &ServiceToken) -> Result<ServiceHandle, ChordError>;

  /// # Errors
  fn observe(
    &self,
    service: &ServiceToken,
    handler: ServiceObserver,
  ) -> Result<Disposer, ChordError>;

  fn ready(&self, context: &Context) -> BoxFuture<'static, Result<(), ChordError>>;

  fn dispose(&self, context: &Context) -> BoxFuture<'static, Result<(), ChordError>>;
}

#[derive(Clone)]
pub struct RemoteServiceBinding {
  inner: Arc<BindingInner>,
}

struct BindingInner {
  transport: Arc<dyn RemoteServiceTransport>,
  allowlist: HashSet<String>,
  report: ErrorReporter,
  assert_access: AccessGuard,
  state: Mutex<BindingState>,
}

struct BindingState {
  modes: HashMap<String, ServiceMode>,
  singletons: IndexMap<String, Arc<SingletonBinding>>,
  keyed: IndexMap<String, Arc<KeyedBinding>>,
  bound: bool,
  readiness_revision: u64,
  binding_transition: Task,
  disposed: bool,
}

impl BindingState {
  fn assert_live(&self) -> Result<(), ChordError> {
    if self.disposed {
      return Err(ChordError::error("Remote service binding is disposed"));
    }
    Ok(())
  }

  fn is_serving(&self) -> bool {
    !self.disposed && self.bound
  }
}

/// # Errors
pub fn create_remote_service_binding(
  options: RemoteServiceBindingOptions,
) -> Result<RemoteServiceBinding, ChordError> {
  let mut allowlist = HashSet::new();
  for id in &options.services {
    if !allowlist.insert(id.clone()) {
      return Err(ChordError::type_error(
        "Remote service binding has duplicate service IDs",
      ));
    }
  }
  Ok(RemoteServiceBinding {
    inner: Arc::new(BindingInner {
      transport: options.transport,
      allowlist,
      report: options.on_error.unwrap_or_else(|| Arc::new(|_| {})),
      assert_access: options.assert_access.unwrap_or_else(|| Arc::new(|| Ok(()))),
      state: Mutex::new(BindingState {
        modes: HashMap::new(),
        singletons: IndexMap::new(),
        keyed: IndexMap::new(),
        bound: options.bound,
        readiness_revision: 0,
        binding_transition: ready_task(Ok(())),
        disposed: false,
      }),
    }),
  })
}

impl BindingInner {
  fn handle_access(self: &Arc<Self>) -> AccessGuard {
    let binding = Arc::downgrade(self);
    Arc::new(move || {
      let Some(binding) = binding.upgrade() else {
        return Err(::core::convert::Into::into(ChordError::error(
          "Remote service binding is disposed",
        )));
      };
      lock(&binding.state).assert_live()?;
      (binding.assert_access)()
    })
  }

  fn assert_available(
    &self,
    state: &mut BindingState,
    service_id: &str,
    mode: ServiceMode,
  ) -> Result<(), ChordError> {
    state.assert_live()?;
    if !self.allowlist.contains(service_id) {
      return Err(
        RemoteServiceError::new(
          RemoteServiceErrorCode::ServiceNotAllowed,
          format!("Remote service {service_id} is not allowlisted"),
        )
        .into(),
      );
    }
    if let Some(existing) = state
      .modes
      .get(service_id)
      .filter(|existing| **existing != mode)
    {
      return Err(
        RemoteServiceError::new(
          RemoteServiceErrorCode::ServiceModeMismatch,
          format!("Remote service {service_id} is already used as {existing}"),
        )
        .into(),
      );
    }
    state.modes.insert(service_id.to_owned(), mode);
    Ok(())
  }
}

impl RemoteServiceBinding {
  /// # Errors
  pub fn use_service(
    &self,
    service: &impl AsRef<ServiceToken>,
  ) -> Result<ServiceHandle, ChordError> {
    let service = service.as_ref();
    let inner = &self.inner;
    assert_remotable(service)?;
    let (binding, start) = {
      let mut state = lock(&inner.state);
      inner.assert_available(&mut state, service.id(), ServiceMode::Singleton)?;
      if let Some(binding) = state.singletons.get(service.id()) {
        return Ok(ServiceHandle::facade(binding.facade.clone()));
      }
      let binding = Arc::new_cyclic(|weak: &Weak<SingletonBinding>| {
        let weak = weak.clone();
        let binding_inner = Arc::downgrade(inner);
        SingletonBinding {
          facade: ServiceFacade::new(
            service.id(),
            None,
            Arc::clone(&inner.transport),
            Arc::new(move || {
              let active = weak
                .upgrade()
                .is_some_and(|binding| lock(&binding.state).is_active());
              active
                && binding_inner.upgrade().is_some_and(|inner| {
                  let state = lock(&inner.state);
                  state.is_serving()
                })
            }),
            inner.handle_access(),
            Arc::clone(&inner.report),
          ),
          state: Mutex::new(SingletonPhase::Unbound { revision: 0 }),
        }
      });
      state
        .singletons
        .insert(service.id().to_owned(), Arc::clone(&binding));
      state.readiness_revision += 1;
      (binding, state.bound)
    };
    if start {
      let revision = 0;
      let starting = spawn_eager(start_singleton(
        Arc::clone(inner),
        service.id().to_owned(),
        Arc::clone(&binding),
        revision,
      ));
      transition_singleton(&binding.state, |phase| {
        (phase.attach_task(revision, starting.clone()), ())
      });
      let weak_binding = Arc::downgrade(&binding);
      let weak_inner = Arc::downgrade(inner);
      spawn_detached(async move {
        if let Err(error) = starting.await {
          let (Some(binding), Some(inner)) = (weak_binding.upgrade(), weak_inner.upgrade()) else {
            return;
          };
          let current = {
            let binding_state = lock(&binding.state);
            binding_state.is_current(revision)
          };
          let live = {
            let state = lock(&inner.state);
            state.is_serving()
          };
          if current && live {
            (inner.report)(error);
          }
        }
      });
    }
    Ok(ServiceHandle::facade(binding.facade.clone()))
  }

  /// # Errors
  pub fn observe(
    &self,
    service: &impl AsRef<ServiceToken>,
    handler: ServiceObserver,
  ) -> Result<Disposer, ChordError> {
    let service = service.as_ref();
    let inner = &self.inner;
    assert_remotable(service)?;
    let binding = {
      let mut state = lock(&inner.state);
      inner.assert_available(&mut state, service.id(), ServiceMode::Keyed)?;
      if let Some(binding) = state.keyed.get(service.id()) {
        Arc::clone(binding)
      } else {
        let binding = Arc::new(KeyedBinding {
          service: service.clone(),
          transport: Arc::clone(&inner.transport),
          report: Arc::clone(&inner.report),
          assert_access: inner.handle_access(),
          owner: Arc::downgrade(inner),
          instances: InstanceDirectory::new(Readiness::Pending, Arc::clone(&inner.report)),
          state: Mutex::new(if state.bound {
            KeyedPhase::BoundIdle { revision: 0 }
          } else {
            KeyedPhase::Unbound { revision: 0 }
          }),
        });
        state
          .keyed
          .insert(service.id().to_owned(), Arc::clone(&binding));
        state.readiness_revision += 1;
        binding
      }
    };
    binding.observe(handler)
  }

  /// # Errors
  pub fn ready(
    &self,
    context: &Context,
  ) -> impl Future<Output = Result<(), ChordError>> + Send + 'static {
    let inner = Arc::clone(&self.inner);
    let context = context.clone();
    async move {
      loop {
        let (revision, starts) = {
          let state = lock(&inner.state);
          state.assert_live()?;
          let mut starts = vec![state.binding_transition.clone()];
          for binding in state.singletons.values() {
            if let Some(starting) = lock(&binding.state).task() {
              starts.push(starting);
            }
          }
          for binding in state.keyed.values() {
            starts.push(binding.ready());
          }
          (state.readiness_revision, starts)
        };
        await_with_context(try_join_all(starts), &context)
          .await
          .map_err(ChordError::from_shared)??;
        let state = lock(&inner.state);
        state.assert_live()?;
        if revision == state.readiness_revision {
          return Ok(());
        }
      }
    }
  }

  /// # Errors
  pub fn rebind(
    &self,
    bound: bool,
    context: &Context,
  ) -> impl Future<Output = Result<(), ChordError>> + Send + 'static {
    let inner = Arc::clone(&self.inner);
    let context = context.clone();
    let transition: Result<_, ChordError> = (|| {
      let (singletons, keyed) = {
        let mut state = lock(&inner.state);
        state.assert_live()?;
        state.bound = bound;
        state.readiness_revision += 1;
        let singletons: Vec<(String, Arc<SingletonBinding>)> = state
          .singletons
          .iter()
          .map(|(id, binding)| (id.clone(), Arc::clone(binding)))
          .collect();
        let keyed: Vec<Arc<KeyedBinding>> = state.keyed.values().cloned().collect();
        (singletons, keyed)
      };
      let mut transitions = Vec::new();
      for (service_id, binding) in singletons {
        let (subscription, revision) =
          transition_singleton(&binding.state, |phase| match phase.revision() {
            None => (SingletonPhase::Closed, (None, None)),
            Some(current) => {
              let revision = current + 1;
              let (next, subscription) = phase.rebind(revision);
              (next, (subscription, Some(revision)))
            }
          });
        let Some(revision) = revision else {
          continue;
        };
        binding.facade.clear();
        let starting = spawn_eager({
          let inner = Arc::clone(&inner);
          let context = context.clone();
          let binding = Arc::clone(&binding);
          async move {
            if let Some(subscription) = subscription {
              subscription.close(&context).await?;
            }
            microtask().await;
            if bound {
              start_singleton(inner, service_id, binding, revision).await?;
            }
            Ok(())
          }
        });
        transition_singleton(&binding.state, |phase| {
          (phase.attach_task(revision, starting.clone()), ())
        });
        transitions.push(starting);
      }
      for binding in keyed {
        transitions.push(spawn_eager(binding.rebind(bound, context.clone())));
      }
      let completion = spawn_eager(async move {
        aggregate_failures(join_all(transitions).await, "Failed to rebind services")
      });
      lock(&inner.state).binding_transition = completion.clone();
      Ok(completion)
    })();
    async move { transition?.await }
  }

  /// # Errors
  pub fn dispose(
    &self,
    context: &Context,
  ) -> impl Future<Output = Result<(), ChordError>> + Send + 'static {
    let closes = (|| {
      let (singletons, keyed) = {
        let mut state = lock(&self.inner.state);
        if state.disposed {
          return None;
        }
        state.disposed = true;
        let singletons: Vec<Arc<SingletonBinding>> = state
          .singletons
          .drain(..)
          .map(|(_, binding)| binding)
          .collect();
        let keyed: Vec<Arc<KeyedBinding>> =
          state.keyed.drain(..).map(|(_, binding)| binding).collect();
        (singletons, keyed)
      };
      let mut closes: Vec<BoxFuture<'static, Result<(), ChordError>>> = Vec::new();
      for binding in singletons {
        let (starting, subscription) = transition_singleton(&binding.state, |phase| {
          let (next, task, subscription) = phase.close();
          (next, (task, subscription))
        });
        binding.facade.clear();
        if let Some(starting) = starting {
          closes.push(starting.map(|_ignored| Ok(())).boxed());
        }
        if let Some(subscription) = subscription {
          closes.push(subscription.close(context));
        }
      }
      for binding in keyed {
        closes.push(spawn_eager(binding.close(context.clone())).boxed());
      }
      Some(closes)
    })();
    async move {
      let Some(closes) = closes else {
        return Ok(());
      };
      aggregate_failures(join_all(closes).await, "Failed to dispose services")
    }
  }
}

impl RemoteServices for RemoteServiceBinding {
  fn use_service(&self, service: &ServiceToken) -> Result<ServiceHandle, ChordError> {
    RemoteServiceBinding::use_service(self, service)
  }

  fn observe(
    &self,
    service: &ServiceToken,
    handler: ServiceObserver,
  ) -> Result<Disposer, ChordError> {
    RemoteServiceBinding::observe(self, service, handler)
  }

  fn ready(&self, context: &Context) -> BoxFuture<'static, Result<(), ChordError>> {
    RemoteServiceBinding::ready(self, context).boxed()
  }

  fn dispose(&self, context: &Context) -> BoxFuture<'static, Result<(), ChordError>> {
    RemoteServiceBinding::dispose(self, context).boxed()
  }
}

async fn start_singleton(
  inner: Arc<BindingInner>,
  service_id: String,
  binding: Arc<SingletonBinding>,
  revision: u64,
) -> Result<(), ChordError> {
  let listener_binding = Arc::downgrade(&binding);
  let report = Arc::clone(&inner.report);
  let listener_service = service_id.clone();
  let subscription: Arc<dyn ServiceSubscription> = Arc::from(
    inner
      .transport
      .subscribe(
        &service_id,
        ServiceMode::Singleton,
        Arc::new(move |update, context| {
          let Some(binding) = listener_binding.upgrade() else {
            return Ok(());
          };
          {
            let state = lock(&binding.state);
            if !state.is_current(revision) {
              return Ok(());
            }
          }
          if let Err(error) =
            apply_singleton_update(&binding.facade, &listener_service, update, context)
          {
            report(error);
          }
          Ok(())
        }),
        &BACKGROUND_CONTEXT,
      )
      .await?,
  );
  microtask().await;
  let stale = {
    let state = lock(&binding.state);
    !state.is_current(revision)
  } || {
    let state = lock(&inner.state);
    !state.is_serving()
  };
  if stale {
    return subscription.close(&BACKGROUND_CONTEXT).await;
  }
  if !install_singleton(&binding.state, revision, &subscription) {
    return subscription.close(&BACKGROUND_CONTEXT).await;
  }
  let snapshot = subscription.snapshot();
  if !snapshot_matches(snapshot, &service_id, ServiceMode::Singleton)
    || snapshot.instances.len() != 1
  {
    return Err(ChordError::error(format!(
      "Remote service {service_id} returned an invalid singleton snapshot"
    )));
  }
  binding
    .facade
    .install(&snapshot.instances[0], &service_delivery_context())?;
  subscription.activate()?;
  transition_singleton(&binding.state, |phase| (phase.finish_start(), ()));
  Ok(())
}

fn install_singleton(
  state: &Mutex<SingletonPhase>,
  revision: u64,
  subscription: &Subscription,
) -> bool {
  transition_singleton(state, |phase| {
    match phase.install(revision, Arc::clone(subscription)) {
      Install::Current(next, _replaced) => (next, true),
      Install::Stale(next, _stale) => (next, false),
    }
  })
}

fn install_keyed(state: &Mutex<KeyedPhase>, revision: u64, subscription: &Subscription) -> bool {
  transition_keyed(state, |phase| {
    match phase.install(revision, Arc::clone(subscription)) {
      Install::Current(next, _replaced) => (next, true),
      Install::Stale(next, _stale) => (next, false),
    }
  })
}

fn apply_singleton_update(
  facade: &ServiceFacade,
  service_id: &str,
  update: ServiceProviderUpdate,
  context: &Context,
) -> Result<(), ChordError> {
  match update {
    ServiceProviderUpdate::Reset { snapshot } => {
      validate_reset_snapshot(&snapshot, service_id, ServiceMode::Singleton)?;
      if let Some(instance) = snapshot.instances.first() {
        facade.install(instance, context)
      } else {
        facade.clear();
        Ok(())
      }
    }
    ServiceProviderUpdate::Unavailable => {
      facade.clear();
      Ok(())
    }
    ServiceProviderUpdate::Replaced { snapshot } => {
      if snapshot.instance.is_some() {
        return Err(ChordError::error(
          "Singleton replacement has an instance address",
        ));
      }
      facade.install(&snapshot, context)
    }
    ServiceProviderUpdate::State {
      instance: None,
      member,
      sequence,
      ops,
    } => facade.update(&member, sequence, &ops, context),
    ServiceProviderUpdate::State {
      instance: Some(_), ..
    }
    | ServiceProviderUpdate::Spawned { .. }
    | ServiceProviderUpdate::Closed { .. } => Ok(()),
  }
}

fn snapshot_matches(
  snapshot: &ServiceSubscriptionSnapshot,
  service_id: &str,
  mode: ServiceMode,
) -> bool {
  snapshot.service_id == service_id && snapshot.mode == mode
}

fn validate_reset_snapshot<'a>(
  snapshot: &'a ServiceSubscriptionSnapshot,
  service_id: &str,
  mode: ServiceMode,
) -> Result<HashMap<&'a str, u64>, ChordError> {
  if !snapshot_matches(snapshot, service_id, mode)
    || (mode == ServiceMode::Singleton && snapshot.instances.len() > 1)
  {
    return Err(ChordError::error(
      "Remote service reset has the wrong service or mode",
    ));
  }
  let mut generations = HashMap::new();
  for instance in &snapshot.instances {
    match (mode, &instance.instance) {
      (ServiceMode::Keyed, Some(address)) => {
        if generations
          .insert(address.key.as_str(), address.generation)
          .is_some()
        {
          return Err(ChordError::error(
            "Remote service reset repeats an instance key",
          ));
        }
      }
      (ServiceMode::Singleton, None) => {}
      (ServiceMode::Keyed, None) | (ServiceMode::Singleton, Some(_)) => {
        return Err(ChordError::error(
          "Remote service reset has an invalid instance address",
        ));
      }
    }
    for member in &instance.members {
      if let ServiceMemberSnapshot::State { ops, .. } = member {
        if ops.len() != 1 || !ops[0].is_replace() {
          return Err(ChordError::error(
            "Remote service reset must contain full root replacements",
          ));
        }
      }
    }
  }
  Ok(generations)
}

fn aggregate_failures(
  results: Vec<Result<(), ChordError>>,
  message: &str,
) -> Result<(), ChordError> {
  let errors: Vec<ChordError> = results.into_iter().filter_map(Result::err).collect();
  if errors.is_empty() {
    Ok(())
  } else {
    Err(AggregateError::new(errors, message).into())
  }
}

fn validate_members(members: &[ServiceMemberSnapshot]) -> Result<(), ChordError> {
  let mut names = HashSet::new();
  for member in members {
    if member.name().is_empty() || !names.insert(member.name()) {
      return Err(ChordError::error(
        "Remote service has invalid member descriptions",
      ));
    }
  }
  Ok(())
}
