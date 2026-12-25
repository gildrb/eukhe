use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::sync::Arc;

use futures::future::BoxFuture;
use futures::FutureExt;

use crate::context::Context;
use crate::error::{BoxError, ChordError};
use crate::json::JsonValue;

use super::state_internals::ReplicatedStateRef;

pub type MethodFuture = BoxFuture<'static, Result<Option<JsonValue>, ChordError>>;

#[derive(Clone, Debug)]
pub enum ServiceMember {
  Method,
  State(ReplicatedStateRef),
  Value(JsonValue),
}

pub trait RemoteServiceObject: Send + Sync + 'static {
  fn members(&self) -> Vec<(String, ServiceMember)>;

  fn invoke(&self, member: &str, args: Vec<JsonValue>, context: &Context) -> MethodFuture;
}

type MethodFn = Arc<dyn Fn(Vec<JsonValue>, Context) -> MethodFuture + Send + Sync>;

#[derive(Clone)]
enum ObjectMember {
  Method(MethodFn),
  State(ReplicatedStateRef),
  Value(JsonValue),
}

#[derive(Clone, Default)]
pub struct ServiceObject {
  members: BTreeMap<String, ObjectMember>,
}

impl ServiceObject {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  #[must_use]
  pub fn method<F, Fut, E>(mut self, name: &str, method: F) -> Self
  where
    F: Fn(Vec<JsonValue>, Context) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Option<JsonValue>, E>> + Send + 'static,
    E: Into<BoxError>,
  {
    let method: MethodFn = Arc::new(move |args, context| {
      method(args, context)
        .map(|result| result.map_err(|error| ChordError::from(error.into())))
        .boxed()
    });
    self
      .members
      .insert(name.to_owned(), ObjectMember::Method(method));
    self
  }

  #[must_use]
  pub fn state(mut self, name: &str, state: impl Into<ReplicatedStateRef>) -> Self {
    self
      .members
      .insert(name.to_owned(), ObjectMember::State(state.into()));
    self
  }

  #[must_use]
  pub fn value(mut self, name: &str, value: JsonValue) -> Self {
    self
      .members
      .insert(name.to_owned(), ObjectMember::Value(value));
    self
  }

  #[must_use]
  pub fn into_object(self) -> Arc<dyn RemoteServiceObject> {
    Arc::new(self)
  }
}

impl fmt::Debug for ServiceObject {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter.debug_set().entries(self.members.keys()).finish()
  }
}

impl RemoteServiceObject for ServiceObject {
  fn members(&self) -> Vec<(String, ServiceMember)> {
    self
      .members
      .iter()
      .map(|(name, member)| {
        let member = match member {
          ObjectMember::Method(_) => ServiceMember::Method,
          ObjectMember::State(state) => ServiceMember::State(state.clone()),
          ObjectMember::Value(value) => ServiceMember::Value(value.clone()),
        };
        (name.clone(), member)
      })
      .collect()
  }

  fn invoke(&self, member: &str, args: Vec<JsonValue>, context: &Context) -> MethodFuture {
    match self.members.get(member) {
      Some(ObjectMember::Method(method)) => method(args, context.clone()),
      Some(ObjectMember::State(_) | ObjectMember::Value(_)) | None => futures::future::ready(Err(
        ChordError::type_error("Service member is not callable"),
      ))
      .boxed(),
    }
  }
}

impl From<ServiceObject> for Arc<dyn RemoteServiceObject> {
  fn from(object: ServiceObject) -> Self {
    Arc::new(object)
  }
}
