mod cascade;
mod contexts;
mod execution;
mod index;
mod invocation;
mod life;
mod mirror;
mod ownership;
mod reservation;
mod runtime;
mod state;
#[cfg(test)]
mod tests;
mod waits;

use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use eukhe_ai::models::Models;
use eukhe_chord::context::Context;
use eukhe_chord::json::JsonValue;
use futures::future::BoxFuture;

use crate::env::ExecutionEnv;
use crate::harness::live::progress::LiveProgress;
use crate::harness::types::{
  Agent, ConversationHandle, LostRequestCost, RegistryReader, RegistrySnapshot, Settings,
};
use crate::session::{Session, SessionError, SessionResult, Tx};
use crate::types::{AnyTaskRecord, ConversationId, Storage, TaskOutcome, TaskOutcomeError};

pub use cascade::TaskAbortResult;
pub(crate) use cascade::{ConversationAbortCause, ConversationAbortReach};
pub use execution::DefinitionKept;
pub(crate) use invocation::InvocationBinding;
#[cfg(test)]
pub(crate) use state::IndexSizes;

use state::State;

const SCAN_PAGE_SIZE: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SchedulerOutcome {
  Faulted { error: TaskOutcomeError },
  Orphaned { reason: String },
}

impl SchedulerOutcome {
  #[must_use]
  pub(crate) fn outcome(&self) -> TaskOutcome<JsonValue> {
    match self {
      Self::Faulted { error } => TaskOutcome::Faulted {
        error: error.clone(),
      },
      Self::Orphaned { reason } => TaskOutcome::Orphaned {
        reason: reason.clone(),
      },
    }
  }
}

pub(crate) type AgentResolver = Arc<
  dyn Fn(ConversationId, RegistrySnapshot, Context) -> BoxFuture<'static, SessionResult<Agent>>
    + Send
    + Sync,
>;

pub(crate) type EnvBuilder = Arc<
  dyn Fn(ConversationId, Context) -> BoxFuture<'static, SessionResult<Option<Arc<dyn ExecutionEnv>>>>
    + Send
    + Sync,
>;

pub(crate) type SettleOutcome = Arc<
  dyn Fn(Tx, AnyTaskRecord, SchedulerOutcome) -> BoxFuture<'static, SessionResult<()>>
    + Send
    + Sync,
>;

pub(crate) type WithdrawInputs =
  Arc<dyn Fn(Tx, ConversationId) -> BoxFuture<'static, SessionResult<()>> + Send + Sync>;

pub(crate) type ConversationSource = Arc<
  dyn Fn(
      ConversationId,
      InvocationBinding,
      Context,
    ) -> BoxFuture<'static, SessionResult<Option<Arc<dyn ConversationHandle>>>>
    + Send
    + Sync,
>;

pub(crate) struct TaskSchedulerOptions {
  pub(crate) session: Session,
  pub(crate) registry: Arc<dyn RegistryReader>,
  pub(crate) models: Models,
  pub(crate) agent: AgentResolver,
  pub(crate) settings: Arc<dyn Fn() -> Settings + Send + Sync>,
  pub(crate) env: EnvBuilder,
  pub(crate) now: Arc<dyn Fn() -> f64 + Send + Sync>,
  pub(crate) report: Arc<dyn Fn(SessionError) + Send + Sync>,
  pub(crate) lost_request_cost: Option<LostRequestCost>,
  pub(crate) settle_outcome: SettleOutcome,
  pub(crate) withdraw_inputs: WithdrawInputs,
  pub(crate) conversation: ConversationSource,
  pub(crate) live_progress: LiveProgress,
  pub(crate) context: Context,
}

#[derive(Clone)]
pub(crate) struct TaskScheduler {
  inner: Arc<Inner>,
}

impl std::fmt::Debug for TaskScheduler {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("TaskScheduler")
      .finish_non_exhaustive()
  }
}

struct Inner {
  session: Session,
  storage: Arc<dyn Storage>,
  registry: Arc<dyn RegistryReader>,
  models: Models,
  agent: AgentResolver,
  settings: Arc<dyn Fn() -> Settings + Send + Sync>,
  env: EnvBuilder,
  now: Arc<dyn Fn() -> f64 + Send + Sync>,
  report: Arc<dyn Fn(SessionError) + Send + Sync>,
  lost_request_cost: Option<LostRequestCost>,
  settle_outcome: SettleOutcome,
  withdraw_inputs: WithdrawInputs,
  conversation: ConversationSource,
  live_progress: LiveProgress,
  context: Context,
  state: Mutex<State>,
  this: Weak<Inner>,
}

impl Inner {
  fn lock(&self) -> MutexGuard<'_, State> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn arc(&self) -> Arc<Inner> {
    self
      .this
      .upgrade()
      .expect("a live scheduler reference exists while its methods run")
  }

  fn report(&self, error: SessionError) {
    (self.report)(error);
  }

  fn closing(&self) -> bool {
    self.lock().closing
  }

  fn fail_session(&self, error: SessionError) {
    if !self.closing() && self.session.assert_usable().is_ok() {
      self.session.fail(error);
    }
  }
}

impl TaskScheduler {
  pub(crate) fn new(options: TaskSchedulerOptions) -> Self {
    let storage = Arc::clone(options.session.storage());
    Self {
      inner: Arc::new_cyclic(|this| Inner {
        session: options.session,
        storage,
        registry: options.registry,
        models: options.models,
        agent: options.agent,
        settings: options.settings,
        env: options.env,
        now: options.now,
        report: options.report,
        lost_request_cost: options.lost_request_cost,
        settle_outcome: options.settle_outcome,
        withdraw_inputs: options.withdraw_inputs,
        conversation: options.conversation,
        live_progress: options.live_progress,
        context: options.context,
        state: Mutex::new(State::default()),
        this: this.clone(),
      }),
    }
  }

  /// # Errors
  pub(crate) async fn open(&self, cx: &Context) -> SessionResult<()> {
    self.inner.open(cx).await
  }

  #[cfg(test)]
  pub(crate) fn index_sizes(&self) -> IndexSizes {
    let state = self.inner.lock();
    IndexSizes {
      live: state.live.len(),
      settled: state.settled.len(),
      edges: state.edges.len(),
      below: state.below.values().map(indexmap::IndexSet::len).sum(),
      roots: state.roots.len(),
      unloaded: state.unloaded.len(),
      drop_queue: state.drop_queue.len(),
    }
  }

  pub(crate) fn resume(&self) {
    self.inner.lock().enabled = true;
    self.inner.kick();
  }

  pub(crate) fn join(&self) -> impl Future<Output = ()> + Send + 'static {
    let invocations: Vec<_> = self.inner.lock().invocations.values().cloned().collect();
    for invocation in &invocations {
      invocation.controller.abort(None);
    }
    let done: Vec<_> = invocations
      .iter()
      .map(|invocation| invocation.done())
      .collect();
    async move {
      futures::future::join_all(done).await;
    }
  }
}
