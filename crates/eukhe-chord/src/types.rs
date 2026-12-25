use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use futures::future::BoxFuture;

use crate::callback::{Disposer, Outcome};
use crate::context::Context;
use crate::delta::Op;
use crate::error::{BoxError, ChordError, ErrorReporter};
use crate::json::JsonValue;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeliveryKind {
  Hydrate,
  Update,
}

impl DeliveryKind {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Hydrate => "hydrate",
      Self::Update => "update",
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ReplicatedStateDelivery {
  pub kind: DeliveryKind,
  pub sequence: u64,
}

#[derive(Clone)]
pub struct StateListener {
  listener: Arc<dyn Fn(JsonValue, Context, ReplicatedStateDelivery) -> Outcome + Send + Sync>,
}

impl StateListener {
  pub fn new<F, R>(listener: F) -> Self
  where
    F: Fn(JsonValue, Context, ReplicatedStateDelivery) -> R + Send + Sync + 'static,
    R: Into<Outcome>,
  {
    Self {
      listener: Arc::new(move |value, context, delivery| listener(value, context, delivery).into()),
    }
  }

  pub(crate) fn call(
    &self,
    value: JsonValue,
    context: Context,
    delivery: ReplicatedStateDelivery,
  ) -> Outcome {
    (self.listener)(value, context, delivery)
  }
}

impl fmt::Debug for StateListener {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str("StateListener")
  }
}

pub trait ReplicatedState: Send + Sync {
  fn value(&self) -> Option<JsonValue>;

  fn subscribe(&self, listener: StateListener) -> Disposer;
}

#[derive(Clone, Debug)]
pub struct ReplicatedStateSourceFrame {
  pub cursor: i64,
  pub value: JsonValue,
  pub ops: Arc<[Op]>,
  pub context: Context,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReplicatedStateSourceSnapshot {
  pub value: JsonValue,
  pub cursor: i64,
}

pub type SourceFrameListener = Arc<dyn Fn(ReplicatedStateSourceFrame) + Send + Sync>;

pub trait ReplicatedStateSourceAttachment: Send + Sync {
  fn snapshot(&self) -> ReplicatedStateSourceSnapshot;

  /// # Errors
  fn activate(&self, listener: SourceFrameListener) -> Result<(), BoxError>;

  /// # Errors
  fn dispose(&self) -> Result<(), BoxError>;
}

pub trait ReplicatedStateSource: Send + Sync {
  /// # Errors
  fn attach(&self) -> Result<Box<dyn ReplicatedStateSourceAttachment>, BoxError>;
}

#[derive(Clone, Default)]
pub struct ReplicatedStateSourceOptions {
  pub on_error: Option<ErrorReporter>,
}

impl fmt::Debug for ReplicatedStateSourceOptions {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("ReplicatedStateSourceOptions")
      .field("on_error", &self.on_error.is_some())
      .finish()
  }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServiceToken {
  id: Arc<str>,
  local: bool,
}

impl ServiceToken {
  pub(crate) fn new(id: &str, local: bool) -> Self {
    Self {
      id: Arc::from(id),
      local,
    }
  }

  #[must_use]
  pub fn id(&self) -> &str {
    &self.id
  }

  #[must_use]
  pub fn local(&self) -> bool {
    self.local
  }
}

impl AsRef<ServiceToken> for ServiceToken {
  fn as_ref(&self) -> &ServiceToken {
    self
  }
}

pub struct Service<T> {
  token: ServiceToken,
  contract: PhantomData<fn(T) -> T>,
}

impl<T> Service<T> {
  pub(crate) fn new(token: ServiceToken) -> Self {
    Self {
      token,
      contract: PhantomData,
    }
  }

  #[must_use]
  pub fn id(&self) -> &str {
    self.token.id()
  }

  #[must_use]
  pub fn local(&self) -> bool {
    self.token.local()
  }

  #[must_use]
  pub fn token(&self) -> &ServiceToken {
    &self.token
  }
}

impl<T> Clone for Service<T> {
  fn clone(&self) -> Self {
    Self::new(self.token.clone())
  }
}

impl<T> fmt::Debug for Service<T> {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("Service")
      .field("id", &self.token.id)
      .field("local", &self.token.local)
      .finish()
  }
}

impl<T> AsRef<ServiceToken> for Service<T> {
  fn as_ref(&self) -> &ServiceToken {
    &self.token
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ServiceMode {
  Singleton,
  Keyed,
}

impl ServiceMode {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Singleton => "singleton",
      Self::Keyed => "keyed",
    }
  }

  #[must_use]
  pub fn parse(value: &str) -> Option<Self> {
    if value == "singleton" {
      Some(Self::Singleton)
    } else if value == "keyed" {
      Some(Self::Keyed)
    } else {
      None
    }
  }
}

impl fmt::Display for ServiceMode {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.write_str(self.as_str())
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceCatalogueEntry {
  pub service_id: String,
  pub mode: ServiceMode,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ServiceInstanceAddress {
  pub key: String,
  pub generation: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ServiceMemberSnapshot<O = Op> {
  Method {
    name: String,
  },
  State {
    name: String,
    sequence: u64,
    ops: Arc<[O]>,
  },
}

impl<O> ServiceMemberSnapshot<O> {
  #[must_use]
  pub fn name(&self) -> &str {
    {
      let (Self::Method { name } | Self::State { name, .. }) = self;
      name
    }
  }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServiceInstanceSnapshot<O = Op> {
  pub instance: Option<ServiceInstanceAddress>,
  pub members: Vec<ServiceMemberSnapshot<O>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServiceSubscriptionSnapshot<O = Op> {
  pub service_id: String,
  pub mode: ServiceMode,
  pub instances: Vec<ServiceInstanceSnapshot<O>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ServiceProviderUpdate<O = Op> {
  State {
    instance: Option<ServiceInstanceAddress>,
    member: String,
    sequence: u64,
    ops: Arc<[O]>,
  },
  Reset {
    snapshot: ServiceSubscriptionSnapshot<O>,
  },
  Unavailable,
  Replaced {
    snapshot: ServiceInstanceSnapshot<O>,
  },
  Spawned {
    instance: ServiceInstanceSnapshot<O>,
  },
  Closed {
    instance: ServiceInstanceAddress,
  },
}

impl<O> ServiceProviderUpdate<O> {
  #[must_use]
  pub fn kind(&self) -> &'static str {
    match self {
      Self::State { .. } => "state",
      Self::Reset { .. } => "reset",
      Self::Unavailable => "unavailable",
      Self::Replaced { .. } => "replaced",
      Self::Spawned { .. } => "spawned",
      Self::Closed { .. } => "closed",
    }
  }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServiceCall {
  pub service_id: String,
  pub instance: Option<ServiceInstanceAddress>,
  pub member: String,
  pub args: Vec<JsonValue>,
}

pub type ServiceUpdateListener =
  Arc<dyn Fn(ServiceProviderUpdate, &Context) -> Result<(), ChordError> + Send + Sync>;

pub trait ServiceSubscription: Send + Sync {
  fn snapshot(&self) -> &ServiceSubscriptionSnapshot;

  /// # Errors
  fn activate(&self) -> Result<(), ChordError>;

  fn close(&self, context: &Context) -> BoxFuture<'static, Result<(), ChordError>>;
}

pub trait RemoteServiceTransport: Send + Sync {
  fn invoke(
    &self,
    call: ServiceCall,
    context: &Context,
  ) -> BoxFuture<'static, Result<Option<JsonValue>, ChordError>>;

  fn subscribe(
    &self,
    service_id: &str,
    mode: ServiceMode,
    listener: ServiceUpdateListener,
    context: &Context,
  ) -> BoxFuture<'static, Result<Box<dyn ServiceSubscription>, ChordError>>;
}
