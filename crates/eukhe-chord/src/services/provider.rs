#![allow(clippy::double_must_use)]

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use futures::future::BoxFuture;

use futures::FutureExt;
use indexmap::IndexMap;

use crate::callback::{Closer, Disposer, Outcome};
use crate::context::Context;
use crate::delta::Op;
use crate::error::{collected, ChordError};
use crate::json::JsonValue;
use crate::sync::lock;
use crate::task::settle_detached;
use crate::types::{
  ServiceCall, ServiceCatalogueEntry, ServiceInstanceAddress, ServiceInstanceSnapshot,
  ServiceMemberSnapshot, ServiceMode, ServiceProviderUpdate, ServiceSubscription,
  ServiceSubscriptionSnapshot, ServiceToken, ServiceUpdateListener,
};

use super::assert_remotable;
use super::dispatch::{MethodFuture, RemoteServiceObject, ServiceMember};
use super::errors::{RemoteServiceError, RemoteServiceErrorCode};
use super::state::service_delivery_context;
use super::state_internals::ReplicatedStateRef;
use super::wire::{catalogue_json, decode_service_control_call, ServiceControlCall};

const BUFFER_LIMIT: usize = 100;

fn collect_delivery(errors: &mut Vec<ChordError>, pending: PendingDelivery) {
  if let Err(error) = pending.deliver() {
    errors.push(error);
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ServiceMemberKind {
  Method,
  State,
}

#[derive(Clone)]
enum InstanceMember {
  Method,
  State(ReplicatedStateRef),
}

impl InstanceMember {
  fn kind(&self) -> ServiceMemberKind {
    match self {
      Self::Method => ServiceMemberKind::Method,
      Self::State(_) => ServiceMemberKind::State,
    }
  }
}

struct ClassifiedImplementation {
  implementation: Arc<dyn RemoteServiceObject>,
  members: Vec<(String, InstanceMember)>,
}

type MemberShape = Vec<(String, ServiceMemberKind)>;

struct ProviderInstance {
  address: Option<ServiceInstanceAddress>,
  implementation: Arc<dyn RemoteServiceObject>,
  members: Vec<(String, InstanceMember)>,
  remove_member_listeners: Mutex<Vec<Disposer>>,
  active: AtomicBool,
}

impl ProviderInstance {
  fn deactivate(&self) {
    self.active.store(false, AtomicOrdering::SeqCst);
    let listeners = std::mem::take(&mut *lock(&self.remove_member_listeners));
    for remove in listeners {
      remove.dispose();
    }
  }

  fn member(&self, name: &str) -> Option<&InstanceMember> {
    self
      .members
      .iter()
      .find_map(|(candidate, member)| (candidate == name).then_some(member))
  }
}

type MemberKey = (Option<ServiceInstanceAddress>, String);

type SubscriberBuffer = VecDeque<(ServiceProviderUpdate, Context)>;
type SnapshotSequences = HashMap<MemberKey, u64>;

/// One provider subscriber's lifecycle.
enum SubscriberPhase {
  /// Subscribed, not yet activated.
  Inactive {
    buffer: SubscriberBuffer,
    snapshot_sequences: SnapshotSequences,
  },
  /// Disposed before activation: activation delivers the buffer, then closes.
  Terminating {
    buffer: SubscriberBuffer,
    snapshot_sequences: SnapshotSequences,
  },
  /// Activated: updates deliver as they arrive.
  Active {
    buffer: SubscriberBuffer,
    snapshot_sequences: SnapshotSequences,
  },
  /// A drain is running; close after its last update when requested.
  Draining {
    buffer: SubscriberBuffer,
    snapshot_sequences: SnapshotSequences,
    close_after_drain: bool,
  },
  /// Closed: no further updates.
  Closed,
}

struct ProviderSubscriber {
  listener: ServiceUpdateListener,
  state: Mutex<SubscriberPhase>,
}

/// Apply `transition` to a subscriber's phase under its lock.
fn transition<T>(
  subscriber: &ProviderSubscriber,
  apply: impl FnOnce(SubscriberPhase) -> (SubscriberPhase, T),
) -> T {
  let mut state = lock(&subscriber.state);
  let phase = std::mem::replace(&mut *state, SubscriberPhase::Closed);
  let (next, output) = apply(phase);
  *state = next;
  output
}

fn push_update(
  buffer: &mut SubscriberBuffer,
  snapshot_sequences: &mut SnapshotSequences,
  registration: &ServiceRegistration,
  update: &ServiceProviderUpdate,
  context: &Context,
) {
  if update_covered_by_snapshot(snapshot_sequences, update) {
    return;
  }
  if buffer.len() == BUFFER_LIMIT {
    let snapshot = snapshot_registration(registration);
    buffer.clear();
    snapshot_sequences.clear();
    record_snapshot_sequences(snapshot_sequences, &snapshot.instances);
    buffer.push_back((ServiceProviderUpdate::Reset { snapshot }, context.clone()));
  } else {
    buffer.push_back((update.clone(), context.clone()));
  }
}

impl SubscriberPhase {
  /// Activate delivery: the first call claims a drain.
  fn activate(self) -> (Self, bool) {
    match self {
      Self::Inactive {
        buffer,
        snapshot_sequences,
      } => (
        Self::Draining {
          buffer,
          snapshot_sequences,
          close_after_drain: false,
        },
        true,
      ),
      Self::Terminating {
        buffer,
        snapshot_sequences,
      } => (
        Self::Draining {
          buffer,
          snapshot_sequences,
          close_after_drain: true,
        },
        true,
      ),
      Self::Active { .. } | Self::Draining { .. } | Self::Closed => (self, false),
    }
  }

  /// Start delivering an active subscriber's buffer: only `Active` claims.
  fn start_drain(self) -> (Self, bool) {
    match self {
      Self::Active {
        buffer,
        snapshot_sequences,
      } => (
        Self::Draining {
          buffer,
          snapshot_sequences,
          close_after_drain: false,
        },
        true,
      ),
      other => (other, false),
    }
  }

  /// Pop the next buffered update of a drain.
  fn next_queued(self) -> (Self, Option<(ServiceProviderUpdate, Context)>) {
    match self {
      Self::Draining {
        mut buffer,
        snapshot_sequences,
        close_after_drain,
      } => {
        let entry = buffer.pop_front();
        (
          Self::Draining {
            buffer,
            snapshot_sequences,
            close_after_drain,
          },
          entry,
        )
      }
      other => (other, None),
    }
  }

  /// End a drain: back to `Active`, or closed after a dispose.
  fn finish_drain(self) -> Self {
    match self {
      Self::Draining {
        buffer,
        snapshot_sequences,
        close_after_drain,
      } => {
        if close_after_drain {
          Self::Closed
        } else {
          Self::Active {
            buffer,
            snapshot_sequences,
          }
        }
      }
      other => other,
    }
  }

  /// Queue `update` for a subscriber that is not closed.
  fn enqueue(
    self,
    registration: &ServiceRegistration,
    update: &ServiceProviderUpdate,
    context: &Context,
  ) -> Self {
    match self {
      Self::Closed => Self::Closed,
      Self::Inactive {
        mut buffer,
        mut snapshot_sequences,
      } => {
        push_update(
          &mut buffer,
          &mut snapshot_sequences,
          registration,
          update,
          context,
        );
        Self::Inactive {
          buffer,
          snapshot_sequences,
        }
      }
      Self::Terminating {
        mut buffer,
        mut snapshot_sequences,
      } => {
        push_update(
          &mut buffer,
          &mut snapshot_sequences,
          registration,
          update,
          context,
        );
        Self::Terminating {
          buffer,
          snapshot_sequences,
        }
      }
      Self::Active {
        mut buffer,
        mut snapshot_sequences,
      } => {
        push_update(
          &mut buffer,
          &mut snapshot_sequences,
          registration,
          update,
          context,
        );
        Self::Active {
          buffer,
          snapshot_sequences,
        }
      }
      Self::Draining {
        mut buffer,
        mut snapshot_sequences,
        close_after_drain,
      } => {
        push_update(
          &mut buffer,
          &mut snapshot_sequences,
          registration,
          update,
          context,
        );
        Self::Draining {
          buffer,
          snapshot_sequences,
          close_after_drain,
        }
      }
    }
  }

  /// Close now: answers whether this call changed the phase.
  fn close(self) -> (Self, bool) {
    match self {
      Self::Closed => (Self::Closed, false),
      Self::Inactive { .. }
      | Self::Terminating { .. }
      | Self::Active { .. }
      | Self::Draining { .. } => (Self::Closed, true),
    }
  }

  /// Dispose the provider: close an active subscriber now, drain the final
  /// updates of every other subscriber before closing.
  fn dispose(self) -> Self {
    match self {
      Self::Inactive {
        buffer,
        snapshot_sequences,
      }
      | Self::Terminating {
        buffer,
        snapshot_sequences,
      } => Self::Terminating {
        buffer,
        snapshot_sequences,
      },
      Self::Active { .. } | Self::Closed => Self::Closed,
      Self::Draining {
        buffer,
        snapshot_sequences,
        close_after_drain: _,
      } => Self::Draining {
        buffer,
        snapshot_sequences,
        close_after_drain: true,
      },
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceProviderDefinition {
  pub service: ServiceToken,
  pub mode: ServiceMode,
}

impl ServiceProviderDefinition {
  #[must_use]
  pub fn singleton(service: &impl AsRef<ServiceToken>) -> Self {
    Self {
      service: service.as_ref().clone(),
      mode: ServiceMode::Singleton,
    }
  }

  #[must_use]
  pub fn keyed(service: &impl AsRef<ServiceToken>) -> Self {
    Self {
      service: service.as_ref().clone(),
      mode: ServiceMode::Keyed,
    }
  }
}

struct ServiceRegistration {
  service_id: String,
  mode: ServiceMode,
  singleton: Option<Arc<ProviderInstance>>,
  singleton_shape: Option<MemberShape>,
  instances: IndexMap<String, Arc<ProviderInstance>>,
  generations: HashMap<String, u64>,
  subscribers: Vec<Arc<ProviderSubscriber>>,
}

struct ProviderState {
  registrations: IndexMap<String, ServiceRegistration>,
  disposed: bool,
}

impl ProviderState {
  fn allowed(&mut self, service_id: &str) -> Result<&mut ServiceRegistration, ChordError> {
    self.registrations.get_mut(service_id).ok_or_else(|| {
      RemoteServiceError::new(
        RemoteServiceErrorCode::ServiceNotAllowed,
        format!("Remote service {service_id} is not allowlisted"),
      )
      .into()
    })
  }

  fn allowed_remote(
    &mut self,
    service: &ServiceToken,
  ) -> Result<&mut ServiceRegistration, ChordError> {
    assert_remotable(service)?;
    self.allowed(service.id())
  }

  fn singleton(&mut self, service: &ServiceToken) -> Result<&mut ServiceRegistration, ChordError> {
    let registration = self.allowed_remote(service)?;
    registration.assert_mode(ServiceMode::Singleton)?;
    Ok(registration)
  }
}

impl ServiceRegistration {
  fn assert_mode(&self, mode: ServiceMode) -> Result<(), ChordError> {
    if self.mode != mode {
      return Err(
        RemoteServiceError::new(
          RemoteServiceErrorCode::ServiceModeMismatch,
          format!(
            "Remote service {} is {}, not {mode}",
            self.service_id, self.mode
          ),
        )
        .into(),
      );
    }
    Ok(())
  }

  fn classify_singleton(
    &self,
    implementation: Arc<dyn RemoteServiceObject>,
  ) -> Result<(ClassifiedImplementation, MemberShape), ChordError> {
    let classified = classify_remote_service_implementation(&self.service_id, implementation)?;
    let shape = member_shape(&classified.members);
    if self
      .singleton_shape
      .as_ref()
      .is_some_and(|current| current != &shape)
    {
      return Err(
        RemoteServiceError::new(
          RemoteServiceErrorCode::ServiceMemberMismatch,
          format!(
            "Remote service {} replacement must preserve its member shape",
            self.service_id
          ),
        )
        .into(),
      );
    }
    Ok((classified, shape))
  }
}

struct ProviderInner {
  catalogue: Arc<[ServiceCatalogueEntry]>,
  state: Mutex<ProviderState>,
}

#[derive(Clone)]
pub struct RemoteServiceProvider {
  inner: Arc<ProviderInner>,
}

impl RemoteServiceProvider {
  /// # Errors
  pub fn new(
    entries: impl IntoIterator<Item = ServiceProviderDefinition>,
  ) -> Result<Self, ChordError> {
    let definitions: Vec<ServiceProviderDefinition> = entries.into_iter().collect();
    for definition in &definitions {
      if definition.service.local() {
        return Err(ChordError::type_error(format!(
          "Local service {} cannot be published remotely",
          definition.service.id()
        )));
      }
    }
    let mut registrations = IndexMap::new();
    for definition in &definitions {
      let id = definition.service.id().to_owned();
      if registrations.contains_key(&id) {
        return Err(ChordError::type_error(
          "Remote service catalogue contains duplicate IDs",
        ));
      }
      registrations.insert(
        id.clone(),
        ServiceRegistration {
          service_id: id,
          mode: definition.mode,
          singleton: None,
          singleton_shape: None,
          instances: IndexMap::new(),
          generations: HashMap::new(),
          subscribers: Vec::new(),
        },
      );
    }
    let catalogue = definitions
      .iter()
      .map(|definition| ServiceCatalogueEntry {
        service_id: definition.service.id().to_owned(),
        mode: definition.mode,
      })
      .collect();
    Ok(Self {
      inner: Arc::new(ProviderInner {
        catalogue,
        state: Mutex::new(ProviderState {
          registrations,
          disposed: false,
        }),
      }),
    })
  }

  #[must_use]
  pub fn catalogue(&self) -> &[ServiceCatalogueEntry] {
    &self.inner.catalogue
  }

  #[must_use]
  pub fn same(&self, other: &Self) -> bool {
    Arc::ptr_eq(&self.inner, &other.inner)
  }

  /// # Errors
  pub fn provide(
    &self,
    service: &impl AsRef<ServiceToken>,
    implementation: impl Into<Arc<dyn RemoteServiceObject>>,
  ) -> Result<(), ChordError> {
    let service = service.as_ref();
    let implementation = implementation.into();
    let mut state = self.lock_active()?;
    let registration = state.singleton(service)?;
    if registration.singleton.is_some() {
      return Err(
        RemoteServiceError::new(
          RemoteServiceErrorCode::ServiceModeMismatch,
          format!("Remote service {} already has a provider", service.id()),
        )
        .into(),
      );
    }
    let (classified, shape) = registration.classify_singleton(implementation)?;
    let instance = self.create_instance(registration, classified, None);
    registration.singleton = Some(instance);
    registration.singleton_shape = Some(shape);
    Ok(())
  }

  /// # Errors
  pub fn withdraw(&self, service: &impl AsRef<ServiceToken>) -> Result<(), ChordError> {
    let service = service.as_ref();
    let pending = {
      let mut state = self.lock_active()?;
      let registration = state.singleton(service)?;
      let Some(previous) = registration.singleton.take() else {
        return Ok(());
      };
      previous.deactivate();
      enqueue(registration, &ServiceProviderUpdate::Unavailable, None)
    };
    pending.deliver()
  }

  /// # Errors
  pub fn validate_replacement(
    &self,
    service: &impl AsRef<ServiceToken>,
    implementation: impl Into<Arc<dyn RemoteServiceObject>>,
  ) -> Result<(), ChordError> {
    let service = service.as_ref();
    let implementation = implementation.into();
    let mut state = self.lock_active()?;
    state
      .singleton(service)?
      .classify_singleton(implementation)
      .map(drop)
  }

  /// # Errors
  pub fn replace(
    &self,
    service: &impl AsRef<ServiceToken>,
    implementation: impl Into<Arc<dyn RemoteServiceObject>>,
  ) -> Result<(), ChordError> {
    let service = service.as_ref();
    let implementation = implementation.into();
    let pending = {
      let mut state = self.lock_active()?;
      let registration = state.singleton(service)?;
      let (classified, shape) = registration.classify_singleton(implementation)?;
      let replacement = self.create_instance(registration, classified, None);
      if let Some(previous) = registration.singleton.take() {
        previous.deactivate();
      }
      let snapshot = snapshot_instance(&replacement);
      registration.singleton = Some(replacement);
      registration.singleton_shape = Some(shape);
      enqueue(
        registration,
        &ServiceProviderUpdate::Replaced { snapshot },
        None,
      )
    };
    pending.deliver()
  }

  /// # Errors
  pub fn use_service(
    &self,
    service: &impl AsRef<ServiceToken>,
  ) -> Result<Arc<dyn RemoteServiceObject>, ChordError> {
    let service = service.as_ref();
    let mut state = self.lock_active()?;
    let registration = state.allowed_remote(service)?;
    let Some(singleton) = registration.singleton.as_ref() else {
      return Err(::core::convert::Into::into({
        RemoteServiceError::new(
          RemoteServiceErrorCode::ServiceNotFound,
          format!("Remote service {} has no local provider", service.id()),
        )
      }));
    };
    Ok(Arc::clone(&singleton.implementation))
  }

  /// # Errors
  pub fn spawn(
    &self,
    service: &impl AsRef<ServiceToken>,
    key: &str,
    implementation: impl Into<Arc<dyn RemoteServiceObject>>,
  ) -> Result<Closer, ChordError> {
    let service = service.as_ref();
    let implementation = implementation.into();
    let (pending, instance, address) = {
      let mut state = self.lock_active()?;
      let registration = state.allowed_remote(service)?;
      if key.is_empty() {
        return Err(ChordError::type_error(
          "Remote service instance key must not be empty",
        ));
      }
      registration.assert_mode(ServiceMode::Keyed)?;
      if registration.instances.contains_key(key) {
        return Err(
          RemoteServiceError::new(
            RemoteServiceErrorCode::ServiceModeMismatch,
            format!(
              "Remote service {} already has a live instance with key {key}",
              service.id()
            ),
          )
          .into(),
        );
      }
      let generation = registration.generations.get(key).copied().unwrap_or(0) + 1;
      registration.generations.insert(key.to_owned(), generation);
      let address = ServiceInstanceAddress {
        key: key.to_owned(),
        generation,
      };
      let classified =
        classify_remote_service_implementation(&registration.service_id, implementation)?;
      let instance = self.create_instance(registration, classified, Some(&address));
      registration
        .instances
        .insert(key.to_owned(), Arc::clone(&instance));
      let snapshot = snapshot_instance(&instance);
      let pending = enqueue(
        registration,
        &ServiceProviderUpdate::Spawned { instance: snapshot },
        None,
      );
      (pending, instance, address)
    };
    let closer = self.instance_closer(service.id(), instance, address);
    pending.deliver()?;
    Ok(closer)
  }

  fn instance_closer(
    &self,
    service_id: &str,
    instance: Arc<ProviderInstance>,
    address: ServiceInstanceAddress,
  ) -> Closer {
    let provider = Arc::downgrade(&self.inner);
    let service_id = service_id.to_owned();
    let closed = AtomicBool::new(false);
    Closer::new(move || {
      if closed.swap(true, AtomicOrdering::SeqCst) {
        return Ok(());
      }
      let Some(provider) = provider.upgrade() else {
        return Ok(());
      };
      let pending = {
        let mut state = lock(&provider.state);
        let Some(registration) = state.registrations.get_mut(&service_id) else {
          return Ok(());
        };
        instance.deactivate();
        registration.instances.shift_remove(&address.key);
        enqueue(
          registration,
          &ServiceProviderUpdate::Closed {
            instance: address.clone(),
          },
          None,
        )
      };
      pending.deliver()
    })
  }

  #[must_use]
  pub fn invoke(&self, call: ServiceCall, context: &Context) -> MethodFuture {
    let target = (|| {
      let mut state = self.lock_active()?;
      let registration = state.allowed(&call.service_id)?;
      let instance = resolve_instance(registration, call.instance.as_ref())?;
      match instance.member(&call.member) {
        None => Err(
          RemoteServiceError::new(
            RemoteServiceErrorCode::ServiceMemberNotFound,
            format!(
              "Unknown remote service member {}.{}",
              call.service_id, call.member
            ),
          )
          .into(),
        ),
        Some(InstanceMember::State(_)) => Err(
          RemoteServiceError::new(
            RemoteServiceErrorCode::ServiceMemberMismatch,
            format!(
              "Remote service member {}.{} is not a method",
              call.service_id, call.member
            ),
          )
          .into(),
        ),
        Some(InstanceMember::Method) => Ok(Arc::clone(&instance.implementation)),
      }
    })();
    target.map_or_else(
      |error| futures::future::ready(Err(error)).boxed(),
      |implementation| implementation.invoke(&call.member, call.args, context),
    )
  }

  /// # Errors
  pub fn subscribe(
    &self,
    service_id: &str,
    mode: ServiceMode,
    listener: ServiceUpdateListener,
  ) -> Result<ProviderSubscription, ChordError> {
    let mut state = self.lock_active()?;
    let registration = state.allowed(service_id)?;
    registration.assert_mode(mode)?;
    if registration.mode == ServiceMode::Singleton && registration.singleton.is_none() {
      return Err(
        RemoteServiceError::new(
          RemoteServiceErrorCode::ServiceNotFound,
          format!("Remote service {service_id} has no provider"),
        )
        .into(),
      );
    }
    let snapshot = snapshot_registration(registration);
    let mut snapshot_sequences = HashMap::new();
    record_snapshot_sequences(&mut snapshot_sequences, &snapshot.instances);
    let subscriber = Arc::new(ProviderSubscriber {
      listener,
      state: Mutex::new(SubscriberPhase::Inactive {
        buffer: VecDeque::new(),
        snapshot_sequences,
      }),
    });
    registration.subscribers.push(Arc::clone(&subscriber));
    Ok(ProviderSubscription {
      provider: Arc::downgrade(&self.inner),
      service_id: service_id.to_owned(),
      subscriber,
      snapshot,
    })
  }

  /// # Errors
  pub fn dispose(&self) -> Result<(), ChordError> {
    let registrations = {
      let mut state = lock(&self.inner.state);
      if state.disposed {
        return Ok(());
      }
      state.disposed = true;
      std::mem::take(&mut state.registrations)
    };
    let mut errors = Vec::new();
    for (_, mut registration) in registrations {
      if let Some(singleton) = registration.singleton.take() {
        singleton.deactivate();
        collect_delivery(
          &mut errors,
          enqueue(&registration, &ServiceProviderUpdate::Unavailable, None),
        );
      }
      let instances: Vec<(String, Arc<ProviderInstance>)> =
        registration.instances.drain(..).collect();
      for (_, instance) in instances {
        instance.deactivate();
        let Some(address) = instance.address.clone() else {
          continue;
        };
        let update = ServiceProviderUpdate::Closed { instance: address };
        collect_delivery(&mut errors, enqueue(&registration, &update, None));
      }
      for subscriber in registration.subscribers.drain(..) {
        transition(&subscriber, |phase| (phase.dispose(), ()));
      }
    }
    collected(errors, "Failed to dispose remote service provider")
  }

  fn lock_active(&self) -> Result<MutexGuard<'_, ProviderState>, ChordError> {
    let state = lock(&self.inner.state);
    if state.disposed {
      return Err(ChordError::error("Remote service provider is disposed"));
    }
    Ok(state)
  }

  fn create_instance(
    &self,
    registration: &ServiceRegistration,
    classified: ClassifiedImplementation,
    address: Option<&ServiceInstanceAddress>,
  ) -> Arc<ProviderInstance> {
    let instance = Arc::new(ProviderInstance {
      address: address.cloned(),
      implementation: classified.implementation,
      members: classified.members,
      remove_member_listeners: Mutex::new(Vec::new()),
      active: AtomicBool::new(true),
    });
    let mut removers = Vec::new();
    for (name, member) in &instance.members {
      let InstanceMember::State(state) = member else {
        continue;
      };
      let provider = Arc::downgrade(&self.inner);
      let weak_instance = Arc::downgrade(&instance);
      let service_id = registration.service_id.clone();
      let member = name.clone();
      let address = address.cloned();
      removers.push(state.internals.subscribe(Arc::new(
        move |ops: &Arc<[Op]>, sequence, context| {
          let active = weak_instance
            .upgrade()
            .is_some_and(|instance| instance.active.load(AtomicOrdering::SeqCst));
          if !active {
            return Ok(());
          }
          let Some(provider) = provider.upgrade() else {
            return Ok(());
          };
          let update = ServiceProviderUpdate::State {
            instance: address.clone(),
            member: member.clone(),
            sequence,
            ops: Arc::clone(ops),
          };
          emit(&provider, &service_id, &update, Some(context))
        },
      )));
    }
    *lock(&instance.remove_member_listeners) = removers;
    instance
  }
}

fn emit(
  provider: &ProviderInner,
  service_id: &str,
  update: &ServiceProviderUpdate,
  context: Option<&Context>,
) -> Result<(), ChordError> {
  let pending = {
    let state = lock(&provider.state);
    let Some(registration) = state.registrations.get(service_id) else {
      return Ok(());
    };
    enqueue(registration, update, context)
  };
  pending.deliver()
}

#[must_use]
struct PendingDelivery {
  service_id: String,
  subscribers: Vec<Arc<ProviderSubscriber>>,
}

impl PendingDelivery {
  fn deliver(self) -> Result<(), ChordError> {
    let mut errors = Vec::new();
    for subscriber in &self.subscribers {
      errors.extend(drain_subscriber(subscriber));
    }
    collected(
      errors,
      &format!(
        "Failed to publish remote service {} update",
        self.service_id
      ),
    )
  }
}

fn enqueue(
  registration: &ServiceRegistration,
  update: &ServiceProviderUpdate,
  context: Option<&Context>,
) -> PendingDelivery {
  let subscribers = registration.subscribers.clone();
  if subscribers.is_empty() {
    return PendingDelivery {
      service_id: registration.service_id.clone(),
      subscribers,
    };
  }
  let delivery_context = context.cloned().unwrap_or_else(service_delivery_context);
  for subscriber in &subscribers {
    transition(subscriber, |phase| {
      (phase.enqueue(registration, update, &delivery_context), ())
    });
  }
  PendingDelivery {
    service_id: registration.service_id.clone(),
    subscribers,
  }
}

fn drain_subscriber(subscriber: &ProviderSubscriber) -> Vec<ChordError> {
  let claimed = transition(subscriber, SubscriberPhase::start_drain);
  if !claimed {
    return Vec::new();
  }
  finish_drain(subscriber)
}

fn finish_drain(subscriber: &ProviderSubscriber) -> Vec<ChordError> {
  let mut errors = Vec::new();
  loop {
    let entry = transition(subscriber, SubscriberPhase::next_queued);
    let Some((update, context)) = entry else {
      break;
    };
    if let Err(error) = (subscriber.listener)(update, &context) {
      errors.push(error);
    }
  }
  transition(subscriber, |phase| (phase.finish_drain(), ()));
  errors
}

pub struct ProviderSubscription {
  provider: Weak<ProviderInner>,
  service_id: String,
  subscriber: Arc<ProviderSubscriber>,
  snapshot: ServiceSubscriptionSnapshot,
}

impl ProviderSubscription {
  #[must_use]
  pub fn snapshot(&self) -> &ServiceSubscriptionSnapshot {
    &self.snapshot
  }

  /// # Errors
  pub fn activate(&self) -> Result<(), ChordError> {
    let claimed = transition(&self.subscriber, SubscriberPhase::activate);
    let errors = if claimed {
      finish_drain(&self.subscriber)
    } else {
      Vec::new()
    };
    collected(errors, "Failed to activate remote service subscription")
  }

  pub fn close(&self) {
    let closed_now = transition(&self.subscriber, SubscriberPhase::close);
    if !closed_now {
      return;
    }
    if let Some(provider) = self.provider.upgrade() {
      let mut state = lock(&provider.state);
      if let Some(registration) = state.registrations.get_mut(&self.service_id) {
        registration
          .subscribers
          .retain(|candidate| !Arc::ptr_eq(candidate, &self.subscriber));
      }
    }
  }
}

impl ServiceSubscription for ProviderSubscription {
  fn snapshot(&self) -> &ServiceSubscriptionSnapshot {
    &self.snapshot
  }

  fn activate(&self) -> Result<(), ChordError> {
    ProviderSubscription::activate(self)
  }

  fn close(&self, _context: &Context) -> BoxFuture<'static, Result<(), ChordError>> {
    ProviderSubscription::close(self);
    futures::future::ready(Ok(())).boxed()
  }
}

fn resolve_instance<'a>(
  registration: &'a ServiceRegistration,
  address: Option<&ServiceInstanceAddress>,
) -> Result<&'a Arc<ProviderInstance>, ChordError> {
  let service_id = &registration.service_id;
  if registration.mode == ServiceMode::Singleton {
    if address.is_some() {
      return Err(
        RemoteServiceError::new(
          RemoteServiceErrorCode::ServiceModeMismatch,
          format!("Remote service {service_id} is singleton"),
        )
        .into(),
      );
    }
    return registration.singleton.as_ref().ok_or_else(|| {
      RemoteServiceError::new(
        RemoteServiceErrorCode::ServiceNotFound,
        format!("Remote service {service_id} has no provider"),
      )
      .into()
    });
  }
  let Some(address) = address else {
    return Err(
      RemoteServiceError::new(
        RemoteServiceErrorCode::ServiceModeMismatch,
        format!("Remote service {service_id} is keyed"),
      )
      .into(),
    );
  };
  let Some(instance) = registration.instances.get(&address.key) else {
    return Err(
      RemoteServiceError::new(
        RemoteServiceErrorCode::ServiceInstanceNotFound,
        format!(
          "Remote service {service_id} has no instance {}",
          address.key
        ),
      )
      .into(),
    );
  };
  if instance.address.as_ref().map(|current| current.generation) != Some(address.generation) {
    return Err(
      RemoteServiceError::new(
        RemoteServiceErrorCode::ServiceStaleInstance,
        format!(
          "Remote service {service_id} instance {} is stale",
          address.key
        ),
      )
      .into(),
    );
  }
  Ok(instance)
}

fn snapshot_registration(registration: &ServiceRegistration) -> ServiceSubscriptionSnapshot {
  let instances = match registration.mode {
    ServiceMode::Singleton => registration
      .singleton
      .iter()
      .map(|instance| snapshot_instance(instance))
      .collect(),
    ServiceMode::Keyed => {
      let mut instances: Vec<&Arc<ProviderInstance>> = registration.instances.values().collect();
      instances.sort_by(|left, right| locale_compare(instance_key(left), instance_key(right)));
      instances
        .into_iter()
        .map(|instance| snapshot_instance(instance))
        .collect()
    }
  };
  ServiceSubscriptionSnapshot {
    service_id: registration.service_id.clone(),
    mode: registration.mode,
    instances,
  }
}

fn instance_key(instance: &ProviderInstance) -> &str {
  instance
    .address
    .as_ref()
    .map_or("", |address| address.key.as_str())
}

fn locale_compare(left: &str, right: &str) -> Ordering {
  let folded = left
    .chars()
    .flat_map(char::to_lowercase)
    .cmp(right.chars().flat_map(char::to_lowercase));
  folded
    .then_with(|| {
      left
        .chars()
        .map(char::is_uppercase)
        .cmp(right.chars().map(char::is_uppercase))
    })
    .then_with(|| left.cmp(right))
}

fn snapshot_instance(instance: &ProviderInstance) -> ServiceInstanceSnapshot {
  let members = instance
    .members
    .iter()
    .map(|(name, member)| match member {
      InstanceMember::Method => ServiceMemberSnapshot::Method { name: name.clone() },
      InstanceMember::State(state) => {
        let snapshot = state.snapshot();
        ServiceMemberSnapshot::State {
          name: name.clone(),
          sequence: snapshot.sequence,
          ops: Arc::from(vec![Op::Replace(snapshot.value)]),
        }
      }
    })
    .collect();
  ServiceInstanceSnapshot {
    instance: instance.address.clone(),
    members,
  }
}

fn record_snapshot_sequences(
  sequences: &mut HashMap<MemberKey, u64>,
  instances: &[ServiceInstanceSnapshot],
) {
  for instance in instances {
    for member in &instance.members {
      if let ServiceMemberSnapshot::State { name, sequence, .. } = member {
        sequences.insert((instance.instance.clone(), name.clone()), *sequence);
      }
    }
  }
}

fn update_covered_by_snapshot(
  sequences: &mut HashMap<MemberKey, u64>,
  update: &ServiceProviderUpdate,
) -> bool {
  match update {
    ServiceProviderUpdate::State {
      instance,
      member,
      sequence,
      ..
    } => {
      let key = (instance.clone(), member.clone());
      let Some(covered) = sequences.get(&key) else {
        return false;
      };
      if sequence <= covered {
        return true;
      }
      sequences.remove(&key);
      false
    }
    ServiceProviderUpdate::Reset { snapshot } => {
      sequences.clear();
      record_snapshot_sequences(sequences, &snapshot.instances);
      false
    }
    ServiceProviderUpdate::Replaced { snapshot } => {
      sequences.clear();
      record_snapshot_sequences(sequences, std::slice::from_ref(snapshot));
      false
    }
    ServiceProviderUpdate::Spawned { instance } => {
      record_snapshot_sequences(sequences, std::slice::from_ref(instance));
      false
    }
    ServiceProviderUpdate::Unavailable => {
      sequences.clear();
      false
    }
    ServiceProviderUpdate::Closed { instance } => {
      sequences.retain(|(address, _), _| address.as_ref() != Some(instance));
      false
    }
  }
}

pub(crate) fn validate_remote_service_implementation(
  service_id: &str,
  implementation: &Arc<dyn RemoteServiceObject>,
) -> Result<(), ChordError> {
  classify_remote_service_implementation(service_id, Arc::clone(implementation)).map(drop)
}

fn classify_remote_service_implementation(
  service_id: &str,
  implementation: Arc<dyn RemoteServiceObject>,
) -> Result<ClassifiedImplementation, ChordError> {
  let mut named: BTreeMap<Vec<u16>, (String, ServiceMember)> = BTreeMap::new();
  for (name, member) in implementation.members() {
    named.insert(name.encode_utf16().collect(), (name, member));
  }
  let mut members = Vec::with_capacity(named.len());
  for (name, member) in named.into_values() {
    match member {
      ServiceMember::Method => members.push((name, InstanceMember::Method)),
      ServiceMember::State(state) => members.push((name, InstanceMember::State(state))),
      ServiceMember::Value(_) => {
        return Err(ChordError::type_error(format!(
          "Remote service member {service_id}.{name} is not remotely exposable"
        )));
      }
    }
  }
  if members.is_empty() {
    return Err(ChordError::type_error(format!(
      "Remote service {service_id} has no members"
    )));
  }
  Ok(ClassifiedImplementation {
    implementation,
    members,
  })
}

fn member_shape(members: &[(String, InstanceMember)]) -> MemberShape {
  members
    .iter()
    .map(|(name, member)| (name.clone(), member.kind()))
    .collect()
}

pub type ServiceUpdatePublisher =
  Arc<dyn Fn(&str, ServiceProviderUpdate, &Context) -> Outcome + Send + Sync>;

#[derive(Clone)]
pub struct RemoteServiceEndpoint {
  provider: RemoteServiceProvider,
  state: Arc<Mutex<EndpointState>>,
}

#[derive(Default)]
struct EndpointState {
  subscriptions: HashMap<String, Arc<ProviderSubscription>>,
  disposed: bool,
}

#[must_use]
pub fn create_remote_service_endpoint(provider: RemoteServiceProvider) -> RemoteServiceEndpoint {
  RemoteServiceEndpoint {
    provider,
    state: Arc::default(),
  }
}

impl RemoteServiceEndpoint {
  pub fn invoke(
    &self,
    call: ServiceCall,
    publish: &ServiceUpdatePublisher,
    context: &Context,
  ) -> MethodFuture {
    if let Some(result) = self.control(&call, publish) {
      futures::future::ready(result).boxed()
    } else {
      self.provider.invoke(call, context)
    }
  }

  fn control(
    &self,
    call: &ServiceCall,
    publish: &ServiceUpdatePublisher,
  ) -> Option<Result<Option<JsonValue>, ChordError>> {
    if lock(&self.state).disposed {
      return Some(Err(ChordError::error(
        "Remote service endpoint is disposed",
      )));
    }
    match decode_service_control_call(call)? {
      ServiceControlCall::Catalogue => Some(Ok(Some(catalogue_json(self.provider.catalogue())))),
      ServiceControlCall::Subscribe {
        subscription_id,
        service_id,
        mode,
      } => Some(self.subscribe(subscription_id, &service_id, mode, publish)),
      ServiceControlCall::Unsubscribe { subscription_id } => {
        let subscription = lock(&self.state).subscriptions.remove(&subscription_id);
        Some(if let Some(subscription) = subscription {
          {
            subscription.close();
            Ok(None)
          }
        } else {
          Err(ChordError::error("Service subscription was not found"))
        })
      }
    }
  }

  fn subscribe(
    &self,
    subscription_id: String,
    service_id: &str,
    mode: ServiceMode,
    publish: &ServiceUpdatePublisher,
  ) -> Result<Option<JsonValue>, ChordError> {
    if lock(&self.state)
      .subscriptions
      .contains_key(&subscription_id)
    {
      return Err(ChordError::error(
        "Service subscription ID is already active",
      ));
    }
    let publish = Arc::clone(publish);
    let id = subscription_id.clone();
    let subscription = Arc::new(self.provider.subscribe(
      service_id,
      mode,
      Arc::new(move |update, context| {
        settle_detached(
          publish(&id, update, context),
          Arc::new(|_ignored: ChordError| {}),
        );
        Ok(())
      }),
    )?);
    lock(&self.state)
      .subscriptions
      .insert(subscription_id, Arc::clone(&subscription));
    subscription.activate()?;
    Ok(Some(subscription.snapshot().to_json()))
  }

  pub fn dispose(&self) {
    let subscriptions = {
      let mut state = lock(&self.state);
      if state.disposed {
        return;
      }
      state.disposed = true;
      std::mem::take(&mut state.subscriptions)
    };
    for subscription in subscriptions.into_values() {
      subscription.close();
    }
  }
}
