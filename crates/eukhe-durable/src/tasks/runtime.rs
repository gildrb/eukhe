use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

use eukhe_ai::models::Models;
use eukhe_chord::context::{AbortSignal, Context};
use eukhe_chord::json::{from_json, to_json, JsonValue};
use futures::future::BoxFuture;
use futures::FutureExt;
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::definition::TaskValue;
use crate::entries::Entry;
use crate::env::ExecutionEnv;
use crate::harness::live::progress::LiveProgress;
use crate::harness::types::{
  Agent, ContextOptions, ContextView, ConversationHandle, HookApi, HookHandlers, RegistrySnapshot,
  Settings,
};
use crate::session::{SessionError, SessionResult, Tx};
use crate::types::DocumentSource;
use crate::types::{
  AnyTaskRecord, ConversationId, DocumentObserver, DocumentReader, EntryData, EntryId, EntryRecord,
  JoinPolicy, JsonObject, TaskAbortReason, TaskId, TaskOutcome, TaskRecord, TaskState, TypedEntry,
};

pub(crate) fn recode<T: Serialize + ?Sized, U: DeserializeOwned>(value: &T) -> SessionResult<U> {
  Ok(from_json(&to_json(value)?)?)
}

fn retype<R, T>(id: TaskId<R>) -> TaskId<T> {
  TaskId::from_number(id.get())
}

pub(super) fn schedule<T, U: Send + 'static>(
  input: Result<T, impl Into<SessionError>>,
  start: impl FnOnce(T) -> BoxFuture<'static, SessionResult<U>>,
) -> BoxFuture<'static, SessionResult<U>> {
  match input {
    Ok(value) => start(value),
    Err(error) => futures::future::ready(Err(error.into())).boxed(),
  }
}

fn settle<T: 'static, U, E: Into<SessionError>>(
  pending: BoxFuture<'static, SessionResult<T>>,
  decode: impl FnOnce(T) -> Result<U, E> + Send + 'static,
) -> BoxFuture<'static, SessionResult<U>> {
  async move { decode(pending.await?).map_err(Into::into) }.boxed()
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunningTask<I = JsonValue, S = JsonValue, R = JsonValue> {
  pub id: TaskId<R>,
  pub conversation_id: ConversationId,
  pub kind: String,
  pub version: u64,
  pub input: I,
  pub owner: Option<TaskId>,
  pub background: bool,
  pub abort_requested: bool,
  pub abort_reason: Option<TaskAbortReason>,
  pub abandon_on_restart: bool,
  pub checkpoint: S,
  pub memos: Option<Arc<JsonObject>>,
  pub started_at: Option<f64>,
  pub ended_at: Option<f64>,
}

impl RunningTask {
  #[must_use]
  pub fn from_record(record: AnyTaskRecord) -> Option<Self> {
    let TaskState::Running { checkpoint } = record.state else {
      return None;
    };
    Some(Self {
      id: record.id,
      conversation_id: record.conversation_id,
      kind: record.kind,
      version: record.version,
      input: record.input,
      owner: record.owner,
      background: record.background,
      abort_requested: record.abort_requested,
      abort_reason: record.abort_reason,
      abandon_on_restart: record.abandon_on_restart,
      checkpoint,
      memos: record.memos,
      started_at: record.started_at,
      ended_at: record.ended_at,
    })
  }

  /// # Errors
  pub fn decode<I: DeserializeOwned, S: DeserializeOwned, R>(
    self,
  ) -> SessionResult<RunningTask<I, S, R>> {
    Ok(RunningTask {
      id: retype(self.id),
      conversation_id: self.conversation_id,
      kind: self.kind,
      version: self.version,
      input: from_json(&self.input)?,
      owner: self.owner,
      background: self.background,
      abort_requested: self.abort_requested,
      abort_reason: self.abort_reason,
      abandon_on_restart: self.abandon_on_restart,
      checkpoint: from_json(&self.checkpoint)?,
      memos: self.memos,
      started_at: self.started_at,
      ended_at: self.ended_at,
    })
  }
}

impl<I, S, R> RunningTask<I, S, R> {
  #[must_use]
  pub fn into_record(self) -> TaskRecord<I, S, R> {
    TaskRecord {
      id: self.id,
      conversation_id: self.conversation_id,
      kind: self.kind,
      version: self.version,
      input: self.input,
      owner: self.owner,
      background: self.background,
      abort_requested: self.abort_requested,
      abort_reason: self.abort_reason,
      abandon_on_restart: self.abandon_on_restart,
      state: TaskState::Running {
        checkpoint: self.checkpoint,
      },
      memos: self.memos,
      started_at: self.started_at,
      ended_at: self.ended_at,
    }
  }

  /// # Errors
  pub fn encode(&self) -> SessionResult<RunningTask>
  where
    I: Serialize,
    S: Serialize,
  {
    Ok(RunningTask {
      id: retype(self.id),
      conversation_id: self.conversation_id,
      kind: self.kind.clone(),
      version: self.version,
      input: to_json(&self.input)?,
      owner: self.owner,
      background: self.background,
      abort_requested: self.abort_requested,
      abort_reason: self.abort_reason,
      abandon_on_restart: self.abandon_on_restart,
      checkpoint: to_json(&self.checkpoint)?,
      memos: self.memos.clone(),
      started_at: self.started_at,
      ended_at: self.ended_at,
    })
  }
}

#[derive(Debug, Clone, PartialEq)]
pub enum NextTaskState<S = JsonValue, R = JsonValue> {
  Running {
    checkpoint: S,
  },
  Waiting {
    checkpoint: S,
    on: Vec<TaskId>,
    policy: JoinPolicy,
  },
  Terminal {
    outcome: TaskOutcome<R>,
  },
}

impl<S, R> NextTaskState<S, R> {
  #[must_use]
  pub fn into_state(self) -> TaskState<S, R> {
    match self {
      Self::Running { checkpoint } => TaskState::Running { checkpoint },
      Self::Waiting {
        checkpoint,
        on,
        policy,
      } => TaskState::Waiting {
        checkpoint,
        on,
        policy,
      },
      Self::Terminal { outcome } => TaskState::Terminal { outcome },
    }
  }

  /// # Errors
  pub fn encode(&self) -> SessionResult<NextTaskState>
  where
    S: Serialize,
    R: Serialize,
  {
    Ok(match self {
      Self::Running { checkpoint } => NextTaskState::Running {
        checkpoint: to_json(checkpoint)?,
      },
      Self::Waiting {
        checkpoint,
        on,
        policy,
      } => NextTaskState::Waiting {
        checkpoint: to_json(checkpoint)?,
        on: on.clone(),
        policy: *policy,
      },
      Self::Terminal { outcome } => NextTaskState::Terminal {
        outcome: recode(outcome)?,
      },
    })
  }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettledTask<R = JsonValue> {
  pub id: TaskId<R>,
  pub conversation_id: ConversationId,
  pub kind: String,
  pub version: u64,
  pub input: JsonValue,
  pub owner: Option<TaskId>,
  pub background: bool,
  pub abort_requested: bool,
  pub abort_reason: Option<TaskAbortReason>,
  pub abandon_on_restart: bool,
  pub outcome: TaskOutcome<R>,
  pub memos: Option<Arc<JsonObject>>,
  pub started_at: Option<f64>,
  pub ended_at: Option<f64>,
}

impl SettledTask {
  #[must_use]
  pub fn from_record(record: AnyTaskRecord) -> Option<Self> {
    let TaskState::Terminal { outcome } = record.state else {
      return None;
    };
    Some(Self {
      id: record.id,
      conversation_id: record.conversation_id,
      kind: record.kind,
      version: record.version,
      input: record.input,
      owner: record.owner,
      background: record.background,
      abort_requested: record.abort_requested,
      abort_reason: record.abort_reason,
      abandon_on_restart: record.abandon_on_restart,
      outcome,
      memos: record.memos,
      started_at: record.started_at,
      ended_at: record.ended_at,
    })
  }

  /// # Errors
  pub fn decode<R: DeserializeOwned>(self) -> SessionResult<SettledTask<R>> {
    Ok(SettledTask {
      id: retype(self.id),
      conversation_id: self.conversation_id,
      kind: self.kind,
      version: self.version,
      input: self.input,
      owner: self.owner,
      background: self.background,
      abort_requested: self.abort_requested,
      abort_reason: self.abort_reason,
      abandon_on_restart: self.abandon_on_restart,
      outcome: recode(&self.outcome)?,
      memos: self.memos,
      started_at: self.started_at,
      ended_at: self.ended_at,
    })
  }
}

impl<R> SettledTask<R> {
  #[must_use]
  pub fn into_record(self) -> TaskRecord<JsonValue, JsonValue, R> {
    TaskRecord {
      id: self.id,
      conversation_id: self.conversation_id,
      kind: self.kind,
      version: self.version,
      input: self.input,
      owner: self.owner,
      background: self.background,
      abort_requested: self.abort_requested,
      abort_reason: self.abort_reason,
      abandon_on_restart: self.abandon_on_restart,
      state: TaskState::Terminal {
        outcome: self.outcome,
      },
      memos: self.memos,
      started_at: self.started_at,
      ended_at: self.ended_at,
    }
  }
}

pub type TaskCommitChange = Box<
  dyn FnOnce(Tx, RunningTask) -> BoxFuture<'static, SessionResult<Option<NextTaskState>>> + Send,
>;

pub trait TaskRuntimeBackend: DocumentReader + DocumentObserver {
  fn task_id(&self) -> TaskId;
  fn conversation_id(&self) -> ConversationId;
  fn signal(&self) -> AbortSignal;
  fn registry(&self) -> RegistrySnapshot;
  fn agent(&self, cx: &Context) -> BoxFuture<'static, SessionResult<Arc<Agent>>>;
  fn settings(&self) -> Settings;
  fn models(&self) -> Models;
  fn lost_request_cost(&self, key: &str) -> Option<u64>;
  fn env(&self, cx: &Context) -> BoxFuture<'static, SessionResult<Option<Arc<dyn ExecutionEnv>>>>;
  fn hook_handlers(&self) -> BoxFuture<'static, SessionResult<Vec<HookHandlers>>>;
  fn report_failure(&self, error: SessionError);
  fn commit(&self, change: TaskCommitChange, cx: &Context)
    -> BoxFuture<'static, SessionResult<()>>;
  fn memo(&self, name: &str, cx: &Context) -> BoxFuture<'static, SessionResult<Option<JsonValue>>>;
  fn memo_or_store(
    &self,
    name: &str,
    candidate: JsonValue,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<JsonValue>>;
  fn get_task(
    &self,
    id: TaskId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<AnyTaskRecord>>>;
  fn wait_for_task(
    &self,
    id: TaskId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<SettledTask>>;
  fn abort_owned(&self, id: TaskId, cx: &Context) -> BoxFuture<'static, SessionResult<()>>;
  fn outcomes(
    &self,
    ids: Vec<TaskId>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Vec<TaskOutcome>>>;
  fn conversation(
    &self,
    id: ConversationId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<dyn ConversationHandle>>>>;
  fn entry(
    &self,
    id: EntryId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<EntryRecord>>>;
  fn context(
    &self,
    conversation_id: ConversationId,
    at: Option<EntryId>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<ContextView>>;
  /// # Errors
  fn now(&self) -> SessionResult<f64>;
  /// # Errors
  fn report(&self, error: SessionError) -> SessionResult<()>;
  fn sleep(&self, until: f64, cx: &Context) -> BoxFuture<'static, SessionResult<()>>;
  fn live_progress(&self) -> LiveProgress;
}

type Types<I, S, R, H> = PhantomData<fn() -> (I, S, R, H)>;

pub struct TaskRuntime<I = JsonValue, S = JsonValue, R = JsonValue, H = ()> {
  backend: Arc<dyn TaskRuntimeBackend>,
  types: Types<I, S, R, H>,
}

impl<I, S, R, H> Clone for TaskRuntime<I, S, R, H> {
  fn clone(&self) -> Self {
    Self {
      backend: Arc::clone(&self.backend),
      types: PhantomData,
    }
  }
}

impl<I, S, R, H> std::fmt::Debug for TaskRuntime<I, S, R, H> {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("TaskRuntime")
      .field("task_id", &self.backend.task_id())
      .finish_non_exhaustive()
  }
}

impl<I, S, R, H> TaskRuntime<I, S, R, H>
where
  I: TaskValue,
  S: TaskValue,
  R: TaskValue,
  H: Send + Sync + 'static,
{
  #[must_use]
  pub fn new(backend: Arc<dyn TaskRuntimeBackend>) -> Self {
    Self {
      backend,
      types: PhantomData,
    }
  }

  #[must_use]
  pub fn backend(&self) -> &Arc<dyn TaskRuntimeBackend> {
    &self.backend
  }

  #[must_use]
  pub fn task_id(&self) -> TaskId<R> {
    retype(self.backend.task_id())
  }

  #[must_use]
  pub fn conversation_id(&self) -> ConversationId {
    self.backend.conversation_id()
  }

  #[must_use]
  pub fn signal(&self) -> AbortSignal {
    self.backend.signal()
  }

  #[must_use]
  pub fn registry(&self) -> RegistrySnapshot {
    self.backend.registry()
  }

  #[must_use]
  pub fn agent(&self, cx: &Context) -> BoxFuture<'static, SessionResult<Arc<Agent>>> {
    self.backend.agent(cx)
  }

  #[must_use]
  pub fn settings(&self) -> Settings {
    self.backend.settings()
  }

  #[must_use]
  pub fn models(&self) -> Models {
    self.backend.models()
  }

  #[must_use]
  pub fn lost_request_cost(&self, key: &str) -> Option<u64> {
    self.backend.lost_request_cost(key)
  }

  #[must_use]
  pub fn env(
    &self,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<dyn ExecutionEnv>>>> {
    self.backend.env(cx)
  }

  #[must_use]
  pub fn hooks(&self) -> HookRunner<H> {
    HookRunner {
      backend: Arc::clone(&self.backend),
      hooks: PhantomData,
    }
  }

  #[must_use]
  pub fn hook_api(&self) -> HookApi {
    HookApi::new(Arc::clone(&self.backend))
  }

  pub fn commit<F, Fut>(&self, change: F, cx: &Context) -> BoxFuture<'static, SessionResult<()>>
  where
    F: FnOnce(Tx, RunningTask<I, S, R>) -> Fut + Send + 'static,
    Fut: Future<Output = SessionResult<Option<NextTaskState<S, R>>>> + Send + 'static,
  {
    self.backend.commit(
      Box::new(move |tx, current| {
        async move {
          let next = change(tx, current.decode()?).await?;
          next.map(|next| next.encode()).transpose()
        }
        .boxed()
      }),
      cx,
    )
  }

  #[must_use]
  pub fn memo<T: DeserializeOwned + Send + 'static>(
    &self,
    name: &str,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<T>>> {
    settle(self.backend.memo(name, cx), |memo| {
      memo.as_ref().map(from_json).transpose()
    })
  }

  pub fn memo_or<T: Serialize + DeserializeOwned + Send + 'static>(
    &self,
    name: &str,
    candidate: &T,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<T>> {
    schedule(to_json(candidate), |candidate| {
      settle(self.backend.memo_or_store(name, candidate, cx), |memo| {
        from_json(&memo)
      })
    })
  }

  #[must_use]
  pub fn get_task<T: DeserializeOwned + Send + 'static>(
    &self,
    id: TaskId<T>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<TaskRecord<JsonValue, JsonValue, T>>>> {
    settle(self.backend.get_task(id.erase(), cx), |task| {
      task.as_ref().map(recode).transpose()
    })
  }

  #[must_use]
  pub fn wait_for_task<T: DeserializeOwned + Send + 'static>(
    &self,
    id: TaskId<T>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<SettledTask<T>>> {
    settle(
      self.backend.wait_for_task(id.erase(), cx),
      SettledTask::decode,
    )
  }

  #[must_use]
  pub fn abort_owned<T>(
    &self,
    id: TaskId<T>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<()>> {
    self.backend.abort_owned(id.erase(), cx)
  }

  #[must_use]
  pub fn outcomes<T: DeserializeOwned + Send + 'static>(
    &self,
    ids: &[TaskId<T>],
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Vec<TaskOutcome<T>>>> {
    let outcomes = self
      .backend
      .outcomes(ids.iter().map(|id| id.erase()).collect(), cx);
    settle(outcomes, |outcomes| {
      outcomes.iter().map(recode).collect::<SessionResult<_>>()
    })
  }

  #[must_use]
  pub fn conversation(
    &self,
    id: ConversationId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<dyn ConversationHandle>>>> {
    self.backend.conversation(id, cx)
  }

  #[must_use]
  pub fn entry(
    &self,
    id: EntryId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<EntryRecord>>> {
    self.backend.entry(id, cx)
  }

  #[must_use]
  pub fn typed_entry<D: EntryData + Send + 'static>(
    &self,
    token: &Entry<D>,
    id: EntryId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<TypedEntry<D>>>> {
    let token = *token;
    settle(self.entry(id, cx), move |entry| {
      entry.map_or(Ok(None), |entry| token.narrow(entry))
    })
  }

  #[must_use]
  pub fn context(
    &self,
    conversation_id: ConversationId,
    cx: &Context,
    options: ContextOptions,
  ) -> BoxFuture<'static, SessionResult<ContextView>> {
    self.backend.context(conversation_id, options.at, cx)
  }

  /// # Errors
  pub fn now(&self) -> SessionResult<f64> {
    self.backend.now()
  }

  /// # Errors
  pub fn report(&self, error: SessionError) -> SessionResult<()> {
    self.backend.report(error)
  }

  #[must_use]
  pub fn sleep(&self, until: f64, cx: &Context) -> BoxFuture<'static, SessionResult<()>> {
    self.backend.sleep(until, cx)
  }
}

impl<I, S, R, H> DocumentSource for TaskRuntime<I, S, R, H> {
  type Source = dyn TaskRuntimeBackend;

  fn documents(&self) -> &Self::Source {
    self.backend.as_ref()
  }
}

pub struct HookRunner<H> {
  backend: Arc<dyn TaskRuntimeBackend>,
  hooks: PhantomData<fn() -> H>,
}

impl<H> Clone for HookRunner<H> {
  fn clone(&self) -> Self {
    Self {
      backend: Arc::clone(&self.backend),
      hooks: PhantomData,
    }
  }
}

impl<H: Send + Sync + 'static> HookRunner<H> {
  /// # Errors
  pub fn each<'a, T, Sel, Inv, Fut>(
    &'a self,
    select: Sel,
    invoke: Inv,
  ) -> impl Future<Output = SessionResult<()>> + Send + 'a
  where
    T: Send + 'a,
    Sel: Fn(&H) -> Option<T> + Send + 'a,
    Inv: FnMut(T) -> Fut + Send + 'a,
    Fut: Future<Output = SessionResult<()>> + Send + 'a,
  {
    self.dispatch(HookFailure::Report, select, invoke)
  }

  /// # Errors
  pub fn each_required<'a, T, Sel, Inv, Fut>(
    &'a self,
    select: Sel,
    invoke: Inv,
  ) -> impl Future<Output = SessionResult<()>> + Send + 'a
  where
    T: Send + 'a,
    Sel: Fn(&H) -> Option<T> + Send + 'a,
    Inv: FnMut(T) -> Fut + Send + 'a,
    Fut: Future<Output = SessionResult<()>> + Send + 'a,
  {
    self.dispatch(HookFailure::Propagate, select, invoke)
  }

  #[expect(
    clippy::manual_async_fn,
    reason = "the `Send` bound of the returned future is part of the contract"
  )]
  fn dispatch<'a, T, Sel, Inv, Fut>(
    &'a self,
    failure: HookFailure,
    select: Sel,
    mut invoke: Inv,
  ) -> impl Future<Output = SessionResult<()>> + Send + 'a
  where
    T: Send + 'a,
    Sel: Fn(&H) -> Option<T> + Send + 'a,
    Inv: FnMut(T) -> Fut + Send + 'a,
    Fut: Future<Output = SessionResult<()>> + Send + 'a,
  {
    async move {
      for handlers in self.backend.hook_handlers().await? {
        let Some(handler) = handlers.downcast_ref::<H>().and_then(&select) else {
          continue;
        };
        if let Err(error) = invoke(handler).await {
          match failure {
            HookFailure::Report if !self.backend.signal().aborted() => {
              self.backend.report_failure(error);
            }
            HookFailure::Report | HookFailure::Propagate => return Err(error),
          }
        }
      }
      Ok(())
    }
  }
}

#[derive(Clone, Copy)]
enum HookFailure {
  Report,
  Propagate,
}
