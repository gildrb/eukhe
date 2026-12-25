use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_chord::json::{from_json, to_json, JsonValue};
use futures::future::BoxFuture;
use futures::FutureExt;
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::runtime::{schedule, RunningTask, TaskRuntime, TaskRuntimeBackend};
use crate::session::{SessionError, SessionResult, TaskDefinitionRef};

pub trait TaskValue: Serialize + DeserializeOwned + Send + Sync + 'static {}

impl<T: Serialize + DeserializeOwned + Send + Sync + 'static> TaskValue for T {}

pub type PhaseHandler<I, S, R, H> = Arc<
  dyn Fn(
      RunningTask<I, S, R>,
      TaskRuntime<I, S, R, H>,
      Context,
    ) -> BoxFuture<'static, SessionResult<()>>
    + Send
    + Sync,
>;

pub type TaskInitial<I, S> = Arc<dyn Fn(&I) -> SessionResult<S> + Send + Sync>;

pub type TaskMigrate<I, S> =
  Arc<dyn Fn(&JsonValue, &JsonValue, u64) -> SessionResult<Migrated<I, S>> + Send + Sync>;

#[derive(Debug, Clone, PartialEq)]
pub struct Migrated<I = JsonValue, S = JsonValue> {
  pub input: I,
  pub checkpoint: S,
}

pub struct TaskDefinition<I, S, R, H> {
  name: String,
  version: u64,
  initial: TaskInitial<I, S>,
  phases: HashMap<String, PhaseHandler<I, S, R, H>>,
  abort: PhaseHandler<I, S, R, H>,
  migrate: Option<TaskMigrate<I, S>>,
  hooks: PhantomData<fn() -> H>,
}

fn box_handler<I, S, R, H, F, Fut>(handler: F) -> PhaseHandler<I, S, R, H>
where
  F: Fn(RunningTask<I, S, R>, TaskRuntime<I, S, R, H>, Context) -> Fut + Send + Sync + 'static,
  Fut: Future<Output = SessionResult<()>> + Send + 'static,
{
  Arc::new(move |task, runtime, cx| handler(task, runtime, cx).boxed())
}

impl<I, S, R, H> TaskDefinition<I, S, R, H>
where
  I: TaskValue,
  S: TaskValue,
  R: TaskValue,
  H: Send + Sync + 'static,
{
  pub fn new<Init, Abort, Fut>(
    name: impl Into<String>,
    version: u64,
    initial: Init,
    abort: Abort,
  ) -> Self
  where
    Init: Fn(&I) -> SessionResult<S> + Send + Sync + 'static,
    Abort:
      Fn(RunningTask<I, S, R>, TaskRuntime<I, S, R, H>, Context) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = SessionResult<()>> + Send + 'static,
  {
    Self {
      name: name.into(),
      version,
      initial: Arc::new(initial),
      phases: HashMap::new(),
      abort: box_handler(abort),
      migrate: None,
      hooks: PhantomData,
    }
  }

  #[must_use]
  pub fn phase<F, Fut>(mut self, phase: impl Into<String>, handler: F) -> Self
  where
    F: Fn(RunningTask<I, S, R>, TaskRuntime<I, S, R, H>, Context) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = SessionResult<()>> + Send + 'static,
  {
    self.phases.insert(phase.into(), box_handler(handler));
    self
  }

  #[must_use]
  pub fn migrate<F>(mut self, migrate: F) -> Self
  where
    F: Fn(&JsonValue, &JsonValue, u64) -> SessionResult<Migrated<I, S>> + Send + Sync + 'static,
  {
    self.migrate = Some(Arc::new(migrate));
    self
  }

  #[must_use]
  pub fn name(&self) -> &str {
    &self.name
  }

  #[must_use]
  pub fn version(&self) -> u64 {
    self.version
  }

  /// # Errors
  pub fn initial(&self, input: &I) -> SessionResult<S> {
    (self.initial)(input)
  }

  #[must_use]
  pub fn has_migrate(&self) -> bool {
    self.migrate.is_some()
  }

  fn run(
    handler: &PhaseHandler<I, S, R, H>,
    task: RunningTask,
    runtime: Arc<dyn TaskRuntimeBackend>,
    cx: Context,
  ) -> BoxFuture<'static, SessionResult<()>> {
    schedule(task.decode(), |task| {
      handler(task, TaskRuntime::new(runtime), cx)
    })
  }
}

impl<I, S, R, H> fmt::Debug for TaskDefinition<I, S, R, H> {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("TaskDefinition")
      .field("name", &self.name)
      .field("version", &self.version)
      .finish_non_exhaustive()
  }
}

pub struct Task<I, S, R, H> {
  definition: Arc<TaskDefinition<I, S, R, H>>,
}

impl<I, S, R, H> Clone for Task<I, S, R, H> {
  fn clone(&self) -> Self {
    Self {
      definition: Arc::clone(&self.definition),
    }
  }
}

impl<I, S, R, H> fmt::Debug for Task<I, S, R, H> {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("Task")
      .field("definition", &self.definition)
      .finish()
  }
}

#[must_use]
pub fn define_task<I, S, R, H>(definition: TaskDefinition<I, S, R, H>) -> Task<I, S, R, H>
where
  I: TaskValue,
  S: TaskValue,
  R: TaskValue,
  H: Send + Sync + 'static,
{
  Task {
    definition: Arc::new(definition),
  }
}

impl<I, S, R, H> Task<I, S, R, H>
where
  I: TaskValue,
  S: TaskValue,
  R: TaskValue,
  H: Send + Sync + 'static,
{
  #[must_use]
  pub fn definition(&self) -> &TaskDefinition<I, S, R, H> {
    &self.definition
  }

  #[must_use]
  pub fn erase(&self) -> AnyTask {
    AnyTask(Arc::clone(&self.definition) as Arc<dyn ErasedTaskDefinition>)
  }

  #[must_use]
  pub fn as_definition_ref(&self) -> Arc<dyn TaskDefinitionRef> {
    Arc::clone(&self.definition) as Arc<dyn TaskDefinitionRef>
  }
}

impl<I, S, R, H> From<Task<I, S, R, H>> for AnyTask
where
  I: TaskValue,
  S: TaskValue,
  R: TaskValue,
  H: Send + Sync + 'static,
{
  fn from(task: Task<I, S, R, H>) -> Self {
    task.erase()
  }
}

pub trait ErasedTaskDefinition: TaskDefinitionRef + Any {
  fn has_phase(&self, phase: &str) -> bool;

  fn run_phase(
    &self,
    task: RunningTask,
    runtime: Arc<dyn TaskRuntimeBackend>,
    cx: Context,
  ) -> BoxFuture<'static, SessionResult<()>>;

  fn run_abort(
    &self,
    task: RunningTask,
    runtime: Arc<dyn TaskRuntimeBackend>,
    cx: Context,
  ) -> BoxFuture<'static, SessionResult<()>>;

  fn has_migrate(&self) -> bool;

  fn migrate(
    &self,
    input: &JsonValue,
    checkpoint: &JsonValue,
    from_version: u64,
  ) -> Option<SessionResult<Migrated>>;
}

impl<I, S, R, H> TaskDefinitionRef for TaskDefinition<I, S, R, H>
where
  I: TaskValue,
  S: TaskValue,
  R: TaskValue,
  H: Send + Sync + 'static,
{
  fn name(&self) -> &str {
    &self.name
  }

  fn version(&self) -> u64 {
    self.version
  }

  fn initial(&self, input: &JsonValue) -> SessionResult<JsonValue> {
    let input: I = from_json(input)?;
    Ok(to_json(&(self.initial)(&input)?)?)
  }
}

fn phase_of(checkpoint: &JsonValue) -> Option<&str> {
  checkpoint.get("phase").and_then(JsonValue::as_str)
}

impl<I, S, R, H> ErasedTaskDefinition for TaskDefinition<I, S, R, H>
where
  I: TaskValue,
  S: TaskValue,
  R: TaskValue,
  H: Send + Sync + 'static,
{
  fn has_phase(&self, phase: &str) -> bool {
    self.phases.contains_key(phase)
  }

  fn run_phase(
    &self,
    task: RunningTask,
    runtime: Arc<dyn TaskRuntimeBackend>,
    cx: Context,
  ) -> BoxFuture<'static, SessionResult<()>> {
    let Some(handler) = phase_of(&task.checkpoint).and_then(|phase| self.phases.get(phase)) else {
      return futures::future::ready(Err(SessionError::type_error(
        "erased(...).phases[checkpoint.phase] is not a function",
      )))
      .boxed();
    };
    Self::run(handler, task, runtime, cx)
  }

  fn run_abort(
    &self,
    task: RunningTask,
    runtime: Arc<dyn TaskRuntimeBackend>,
    cx: Context,
  ) -> BoxFuture<'static, SessionResult<()>> {
    Self::run(&self.abort, task, runtime, cx)
  }

  fn has_migrate(&self) -> bool {
    self.has_migrate()
  }

  fn migrate(
    &self,
    input: &JsonValue,
    checkpoint: &JsonValue,
    from_version: u64,
  ) -> Option<SessionResult<Migrated>> {
    let migrate = self.migrate.as_ref()?;
    Some(
      migrate(input, checkpoint, from_version).and_then(|migrated| {
        Ok(Migrated {
          input: to_json(&migrated.input)?,
          checkpoint: to_json(&migrated.checkpoint)?,
        })
      }),
    )
  }
}

#[derive(Clone)]
pub struct AnyTask(Arc<dyn ErasedTaskDefinition>);

impl AnyTask {
  #[must_use]
  pub fn new(definition: Arc<dyn ErasedTaskDefinition>) -> Self {
    Self(definition)
  }

  #[must_use]
  pub fn name(&self) -> &str {
    self.0.name()
  }

  #[must_use]
  pub fn version(&self) -> u64 {
    self.0.version()
  }

  #[must_use]
  pub fn definition(&self) -> &Arc<dyn ErasedTaskDefinition> {
    &self.0
  }

  #[must_use]
  pub fn as_definition_ref(&self) -> Arc<dyn TaskDefinitionRef> {
    Arc::clone(&self.0) as Arc<dyn TaskDefinitionRef>
  }

  #[must_use]
  pub fn ptr_eq(a: &AnyTask, b: &AnyTask) -> bool {
    std::ptr::addr_eq(Arc::as_ptr(&a.0), Arc::as_ptr(&b.0))
  }

  #[must_use]
  pub fn downcast<I, S, R, H>(&self) -> Option<Task<I, S, R, H>>
  where
    I: TaskValue,
    S: TaskValue,
    R: TaskValue,
    H: Send + Sync + 'static,
  {
    let any: Arc<dyn Any + Send + Sync> = Arc::clone(&self.0) as Arc<dyn Any + Send + Sync>;
    any
      .downcast::<TaskDefinition<I, S, R, H>>()
      .ok()
      .map(|definition| Task { definition })
  }
}

impl PartialEq for AnyTask {
  fn eq(&self, other: &Self) -> bool {
    Self::ptr_eq(self, other)
  }
}

impl Eq for AnyTask {}

impl fmt::Debug for AnyTask {
  fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    formatter
      .debug_struct("AnyTask")
      .field("name", &self.name())
      .field("version", &self.version())
      .finish_non_exhaustive()
  }
}
