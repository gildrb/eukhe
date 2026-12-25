mod continuation;
mod conversation;

use std::ops::Deref;
use std::sync::{Arc, Weak};

use eukhe_chord::context::{without_abort_signal, Context};
use eukhe_chord::json::{from_json, JsonValue};

use crate::types::DocumentSource;
use futures::future::{self, BoxFuture};
use futures::FutureExt;

pub use self::continuation::Continuation;
use self::conversation::bound_conversation;
pub use self::conversation::{CapturedContext, Conversation, ConversationEntryQuery, EntryPages};
use crate::env::ExecutionEnv;
use crate::harness::agent::{configure, create_agent, resolve_agent, resolve_settings, AGENT_DOC};
use crate::harness::inbox::{withdraw_queued_inputs, QueueModes, INBOX_DOC};
use crate::harness::live::progress::LiveProgress;
use crate::harness::live::{settle_scheduler_outcome, LIVE_DOC};
use crate::harness::provider::PROVIDER_DOC;
use crate::harness::scheduler::{TaskAbortResult, TaskScheduler, TaskSchedulerOptions};
use crate::harness::submissions::{
  AbortSubmissionResult, SubmissionHandle, SubmissionServices, Submissions,
};
use crate::harness::task_graph::TaskGraphView;
use crate::harness::types::{
  Agent, AgentChange, AgentState, ConversationCreateOptions, ConversationInit, EnvTarget,
  HarnessInspection, HarnessOptions, RegistrySnapshot, Settings,
};
use crate::harness::usage::{add_usage_state, UsageState, USAGE_DOC};
use crate::harness::util::{harness_closed, scan_all};
use crate::harness::view::ConversationViews;
use crate::session::{system_now, Session, SessionError, SessionHooks, SessionResult, Tx};
use crate::tasks::{AnyTask, SettledTask};
use crate::types::{
  AnyTaskRecord, ConversationId, ConversationOwnership, ConversationQuery, ConversationRecord,
  EntryId, Storage, SubmissionId, SubmissionQuery, SubmissionStatus, TaskId, ROOT_CONVERSATION_ID,
};

const SCAN_PAGE_SIZE: usize = 256;

enum CreateTarget {
  Root,
  Independent(ConversationOwnership),
  Fork {
    parent_id: ConversationId,
    at: EntryId,
    ownership: ConversationOwnership,
  },
}

#[derive(Default)]
struct CreateOptions {
  agent: Option<AgentChange>,
  init: Option<ConversationInit>,
}

#[derive(Default)]
pub struct RootOptions {
  pub agent: Option<AgentChange>,
  pub init: Option<ConversationInit>,
}

pub(crate) struct Core {
  session: Session,
  storage: Arc<dyn Storage>,
  options: HarnessOptions,
  now: Arc<dyn Fn() -> f64 + Send + Sync>,
  report: Arc<dyn Fn(SessionError) + Send + Sync>,
  tasks: TaskScheduler,
  submissions: Submissions,
  task_graph: TaskGraphView,
  views: ConversationViews,
  live_progress: LiveProgress,
}

impl Core {
  fn settings(options: &HarnessOptions) -> Settings {
    let current = options.settings.as_ref().map(|source| source.current());
    resolve_settings(current.as_deref())
  }

  pub(super) fn views(&self) -> &ConversationViews {
    &self.views
  }

  pub(crate) fn live_progress(&self) -> &LiveProgress {
    &self.live_progress
  }

  pub(super) fn task_graph(&self) -> &TaskGraphView {
    &self.task_graph
  }

  #[cfg(test)]
  pub(crate) fn tasks(&self) -> &TaskScheduler {
    &self.tasks
  }

  fn resolve_agent(
    &self,
    id: ConversationId,
    snapshot: Option<RegistrySnapshot>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Agent>> {
    let registry = snapshot.unwrap_or_else(|| self.options.registry.snapshot());
    let state = self.session.snapshot(&AGENT_DOC, id, cx);
    let options = self.options.clone();
    let report = Arc::clone(&self.report);
    async move {
      let state: Option<AgentState> = if let Some(value) = state.await? {
        Some(from_json(&JsonValue::Object(value))?)
      } else {
        None
      };
      let settings = Self::settings(&options);
      Ok(resolve_agent(
        state.as_ref(),
        &registry,
        &settings,
        &*report,
      ))
    }
    .boxed()
  }

  fn build_env(
    &self,
    id: ConversationId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Arc<dyn ExecutionEnv>>>> {
    let Some(build) = self.options.env.clone() else {
      return future::ready(Ok(None)).boxed();
    };
    let session = self.session.clone();
    let cx = cx.clone();
    async move {
      let state: Option<AgentState> =
        if let Some(value) = session.snapshot(&AGENT_DOC, id, &cx).await? {
          Some(from_json(&JsonValue::Object(value))?)
        } else {
          None
        };
      let target = EnvTarget {
        conversation_id: id,
        cwd: state.and_then(|state| state.cwd),
        read: Arc::new(session),
      };
      build(target, &cx).await
    }
    .boxed()
  }

  fn generation(&self) -> crate::tasks::AnyTask {
    self
      .options
      .registry
      .snapshot()
      .builtins()
      .generation
      .clone()
  }

  fn compaction(&self) -> crate::tasks::AnyTask {
    self
      .options
      .registry
      .snapshot()
      .builtins()
      .compaction
      .clone()
  }

  fn create(
    self: &Arc<Self>,
    target: CreateTarget,
    options: CreateOptions,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Conversation>> {
    if let Err(error) = self.session.assert_usable() {
      return future::ready(Err(error)).boxed();
    }
    let committed = self.session.commit(
      move |tx: Tx| async move {
        if matches!(target, CreateTarget::Root)
          && tx.conversation(ROOT_CONVERSATION_ID).await?.is_some()
        {
          return Ok(ROOT_CONVERSATION_ID);
        }
        let record = match target {
          CreateTarget::Root => tx.create_root_conversation().await?,
          CreateTarget::Independent(ownership) => tx.create_conversation(ownership).await?,
          CreateTarget::Fork {
            parent_id,
            at,
            ownership,
          } => tx.fork_conversation(parent_id, at, ownership).await?,
        };
        if let Some(agent) = &options.agent {
          configure(&tx, record.id, agent).await?;
        }
        if let Some(init) = options.init {
          init(tx.clone(), record.id).await?;
        }
        Ok(record.id)
      },
      cx,
    );
    let core = Arc::clone(self);
    async move {
      let id = committed.await?;
      Ok(Conversation::new(id, core))
    }
    .boxed()
  }
}

struct HarnessHooks {
  conversation_created: Option<crate::harness::types::ConversationCreated>,
  report: Arc<dyn Fn(SessionError) + Send + Sync>,
  core: Weak<Core>,
}

impl SessionHooks for HarnessHooks {
  fn conversation_created(
    &self,
    tx: Tx,
    record: ConversationRecord,
  ) -> BoxFuture<'static, SessionResult<()>> {
    let hook = self.conversation_created.clone();
    async move {
      tx.doc(&LIVE_DOC, record.id).await?;
      tx.doc(&INBOX_DOC, record.id).await?;
      tx.doc(&USAGE_DOC, record.id).await?;
      tx.doc(&PROVIDER_DOC, record.id).await?;
      create_agent(&tx, &record).await?;
      if let Some(hook) = hook {
        hook(tx, record).await?;
      }
      Ok(())
    }
    .boxed()
  }

  fn before_close(&self) -> BoxFuture<'static, ()> {
    if let Some(core) = self.core.upgrade() {
      core.tasks.join().boxed()
    } else {
      future::ready(()).boxed()
    }
  }

  fn report(&self, error: SessionError) {
    (self.report)(error);
  }
}

#[derive(Clone)]
pub struct Harness {
  core: Arc<Core>,
}

impl std::fmt::Debug for Harness {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter.debug_struct("Harness").finish_non_exhaustive()
  }
}

impl DocumentSource for Harness {
  type Source = Session;

  fn documents(&self) -> &Self::Source {
    &self.core.session
  }
}

impl Deref for Harness {
  type Target = Session;

  fn deref(&self) -> &Session {
    &self.core.session
  }
}

fn upgrade(core: &Weak<Core>) -> SessionResult<Arc<Core>> {
  core.upgrade().ok_or_else(harness_closed)
}

/// Run a callback with the live core, or report the closed Harness.
fn with_core<T, F>(core: &Weak<Core>, run: F) -> BoxFuture<'static, SessionResult<T>>
where
  T: Send + 'static,
  F: FnOnce(Arc<Core>) -> BoxFuture<'static, SessionResult<T>>,
{
  upgrade(core).map_or_else(|error| future::ready(Err(error)).boxed(), run)
}

impl Harness {
  pub(crate) fn core(&self) -> &Arc<Core> {
    &self.core
  }

  /// # Errors
  pub async fn open(
    storage: Arc<dyn Storage>,
    options: HarnessOptions,
    cx: &Context,
  ) -> SessionResult<Self> {
    if let Some(reason) = cx.abort_signal().and_then(|signal| signal.reason()) {
      return Err(SessionError::Aborted(reason));
    }
    let harness = Self::new(storage, options, cx)?;
    if let Err(error) = harness.core.tasks.open(cx).await {
      let _ = harness.close(&without_abort_signal(cx)).await;
      return Err(error);
    }
    Ok(harness)
  }

  fn new(storage: Arc<dyn Storage>, options: HarnessOptions, cx: &Context) -> SessionResult<Self> {
    let report: Arc<dyn Fn(SessionError) + Send + Sync> = if let Some(report) = &options.on_report {
      Arc::clone(report)
    } else {
      Arc::new(|_| {})
    };
    let now: Arc<dyn Fn() -> f64 + Send + Sync> = if let Some(now) = &options.now {
      Arc::clone(now)
    } else {
      Arc::new(system_now)
    };
    let core = Arc::new_cyclic(|weak: &Weak<Core>| {
      let hooks = HarnessHooks {
        conversation_created: options.conversation_created.clone(),
        report: Arc::clone(&report),
        core: weak.clone(),
      };
      let retention_settings = options.settings.clone();
      let session = Session::with_hooks(
        storage,
        Arc::new(hooks),
        Arc::clone(&now),
        Arc::new(move || {
          retention_settings
            .as_ref()
            .and_then(|settings| settings.current().document_retention_ms)
        }),
      );
      let storage = Arc::clone(session.storage());
      let settings_options = options.clone();
      let settings: Arc<dyn Fn() -> Settings + Send + Sync> =
        Arc::new(move || Core::settings(&settings_options));
      let agent_core = weak.clone();
      let env_core = weak.clone();
      let conversation_core = weak.clone();
      let live_progress = LiveProgress::default();
      let tasks = TaskScheduler::new(TaskSchedulerOptions {
        session: session.clone(),
        registry: Arc::clone(&options.registry),
        models: options.models.clone(),
        agent: Arc::new(move |id, snapshot, cx| {
          with_core(&agent_core, move |core| {
            core.resolve_agent(id, Some(snapshot), &cx)
          })
        }),
        settings: Arc::clone(&settings),
        env: Arc::new(move |id, cx| with_core(&env_core, move |core| core.build_env(id, &cx))),
        now: Arc::clone(&now),
        report: Arc::clone(&report),
        lost_request_cost: options.lost_request_cost.clone(),
        settle_outcome: Arc::new(settle_scheduler_outcome),
        withdraw_inputs: Arc::new(withdraw_queued_inputs),
        conversation: Arc::new(move |id, binding, cx| {
          with_core(&conversation_core, move |core| {
            let storage = Arc::clone(&core.storage);
            let read = core
              .session
              .read_on_line(async move { Ok(storage.conversation(id, &cx).await?) });
            async move {
              Ok(read.await?.map(|_| {
                bound_conversation(id, binding, core.submissions.clone(), core.tasks.clone())
              }))
            }
            .boxed()
          })
        }),
        live_progress: live_progress.clone(),
        context: without_abort_signal(cx),
      });
      let submissions = Submissions::new(
        session.clone(),
        submission_services(&now, &settings, weak.clone(), tasks.clone()),
      );
      let task_graph = TaskGraphView::new(session.clone(), Arc::clone(&storage));
      let views = ConversationViews::new(session.clone(), Arc::clone(&storage));
      Core {
        session,
        storage,
        options,
        now,
        report,
        tasks,
        submissions,
        task_graph,
        views,
        live_progress,
      }
    });
    core.submissions.subscribe()?;
    core.task_graph.subscribe()?;
    core.views.subscribe()?;
    Ok(Self { core })
  }

  /// # Errors
  pub fn resume(&self) -> SessionResult<()> {
    self.core.session.assert_usable()?;
    self.core.tasks.resume();
    Ok(())
  }

  #[must_use]
  pub fn root(
    &self,
    options: RootOptions,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Conversation>> {
    self.core.create(
      CreateTarget::Root,
      CreateOptions {
        agent: options.agent,
        init: options.init,
      },
      cx,
    )
  }

  #[must_use]
  pub fn conversation(
    &self,
    id: ConversationId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<Conversation>>> {
    if let Err(error) = self.core.session.assert_usable() {
      return future::ready(Err(error)).boxed();
    }
    let storage = Arc::clone(&self.core.storage);
    let line_cx = cx.clone();
    let read = self
      .core
      .session
      .read_on_line(async move { Ok(storage.conversation(id, &line_cx).await?) });
    let core = Arc::clone(&self.core);
    async move { Ok(read.await?.map(|record| Conversation::new(record.id, core))) }.boxed()
  }

  #[must_use]
  pub fn create_conversation(
    &self,
    options: ConversationCreateOptions,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Conversation>> {
    self.core.create(
      CreateTarget::Independent(options.ownership),
      CreateOptions {
        agent: options.agent,
        init: options.init,
      },
      cx,
    )
  }

  #[must_use]
  pub fn get_task<R>(
    &self,
    id: TaskId<R>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<AnyTaskRecord>>> {
    let storage = Arc::clone(&self.core.storage);
    let id = id.erase();
    let cx = cx.clone();
    self
      .core
      .session
      .read_on_line(async move { Ok(storage.task(id, &cx).await?) })
      .boxed()
  }

  #[must_use]
  pub fn task_definition(&self, name: &str) -> Option<AnyTask> {
    self.core.options.registry.snapshot().task(name).cloned()
  }

  #[must_use]
  pub fn inspect(&self, cx: &Context) -> BoxFuture<'static, SessionResult<HarnessInspection>> {
    let core = Arc::clone(&self.core);
    let cx = cx.clone();
    self
      .core
      .session
      .read_on_line(async move {
        let inspection = core
          .tasks
          .inspect(&core.options.registry.snapshot())
          .await?;
        let mut submissions = Vec::new();
        for status in [SubmissionStatus::Queued, SubmissionStatus::Placed] {
          let query = SubmissionQuery {
            conversation_id: None,
            status: Some(status),
            order: None,
          };
          let storage = &core.storage;
          let query = &query;
          let cx = &cx;
          submissions.extend(
            scan_all(|cursor| async move {
              Ok(
                storage
                  .scan_submissions(query, SCAN_PAGE_SIZE, cursor.as_ref(), cx)
                  .await?,
              )
            })
            .await?,
          );
        }
        submissions.sort_by_key(|record| record.id);
        Ok(HarnessInspection {
          scheduling: inspection.scheduling,
          tasks: inspection.tasks,
          submissions,
        })
      })
      .boxed()
  }

  #[must_use]
  pub fn submission(
    &self,
    id: SubmissionId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Option<SubmissionHandle>>> {
    self.core.submissions.get(id, cx)
  }

  #[must_use]
  pub fn abort_submission(
    &self,
    id: SubmissionId,
    conversation_id: Option<ConversationId>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<AbortSubmissionResult>> {
    self.core.submissions.abort(id, conversation_id, cx)
  }

  #[must_use]
  pub fn abort_task(
    &self,
    id: TaskId,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<TaskAbortResult>> {
    self.core.tasks.abort(id, cx).boxed()
  }

  #[must_use]
  pub fn wait_for_task<R>(
    &self,
    id: TaskId<R>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<SettledTask>> {
    self.core.tasks.resume();
    self.core.tasks.wait_for_task(id.erase(), cx).boxed()
  }

  #[must_use]
  pub fn wait_for_idle(&self, cx: &Context) -> BoxFuture<'static, SessionResult<()>> {
    self.core.tasks.resume();
    self.core.tasks.wait_for_idle(None, cx).boxed()
  }

  #[must_use]
  pub fn usage(&self, cx: &Context) -> BoxFuture<'static, SessionResult<UsageState>> {
    let core = Arc::clone(&self.core);
    let cx = cx.clone();
    let storage = Arc::clone(&core.storage);
    let scan_cx = cx.clone();
    let scanned = core.session.read_on_line(async move {
      let query = ConversationQuery::default();
      let (storage, query, cx) = (&storage, &query, &scan_cx);
      scan_all(|cursor| async move {
        Ok(
          storage
            .scan_conversations(query, SCAN_PAGE_SIZE, cursor.as_ref(), cx)
            .await?,
        )
      })
      .await
    });
    async move {
      let conversations = scanned.await?;
      let mut total = (USAGE_DOC.definition().initial)();
      for conversation in conversations {
        if let Some(value) = core
          .session
          .snapshot(&USAGE_DOC, conversation.id, &cx)
          .await?
        {
          let state: UsageState = from_json(&JsonValue::Object(value))?;
          add_usage_state(&mut total, &state);
        }
      }
      Ok(total)
    }
    .boxed()
  }

  /// # Errors
  #[must_use]
  pub fn close(&self, cx: &Context) -> BoxFuture<'static, SessionResult<()>> {
    self.core.session.close(cx).boxed()
  }
}

fn submission_services(
  now: &Arc<dyn Fn() -> f64 + Send + Sync>,
  settings: &Arc<dyn Fn() -> Settings + Send + Sync>,
  core: Weak<Core>,
  tasks: TaskScheduler,
) -> SubmissionServices {
  let settings = Arc::clone(settings);
  SubmissionServices {
    now: Arc::clone(now),
    queue_modes: Arc::new(move || {
      let settings = settings();
      QueueModes {
        steering_mode: settings.steering_mode,
        follow_up_mode: settings.follow_up_mode,
      }
    }),
    generation: Arc::new(move || {
      if let Some(core) = core.upgrade() {
        Ok(core.generation())
      } else {
        Err(harness_closed())
      }
    }),
    resume: Arc::new(move || tasks.resume()),
  }
}
