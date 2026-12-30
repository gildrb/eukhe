use std::sync::Arc;

use eukhe_chord::context::Context;
use eukhe_types::pi_ai::{Message, UserContent, UserMessage};
use futures::future::{self, BoxFuture};
use futures::{Future, FutureExt};

use super::{Core, CreateOptions, CreateTarget};
use crate::entries::RESET_ENTRY;
use crate::harness::agent::configure;
use crate::harness::context::{context_bounds, read_context, ContextBounds};
use crate::harness::live::run::{create_compaction, timestamp, CompactionInput};
use crate::harness::registry::{RosterChange, RosterFixed};
use crate::harness::scheduler::{
  ConversationAbortCause, ConversationAbortReach, InvocationBinding, TaskScheduler,
};
use crate::harness::submissions::{InputGate, SubmissionHandle, Submissions};
use crate::harness::types::{
  Agent, AgentChange, CompactionReason, CompactionResult, ContextOptions, ContextView,
  ConversationAbortOptions, ConversationCreateOptions, ConversationHandle, FieldChange,
  InputSubmissionDraft, SettledSubmissionRecord, Submission, SubmissionAbort, SubmissionDraft,
  WriteSubmissionDraft,
};
use crate::session::{SessionResult, TransactionScope, Tx};
use crate::types::{
  ConversationId, Cursor, EntryDraft, EntryHead, EntryId, EntryQuery, EntryRecord, Page, ScanOrder,
  SubmissionId, SubmissionRecord, TaskId,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConversationEntryQuery {
  pub min_entry_id: Option<EntryId>,
  pub max_entry_id: Option<EntryId>,
  pub order: Option<ScanOrder>,
}

pub struct EntryPages<'a> {
  conversation: &'a Conversation,
  cx: &'a Context,
  query: ConversationEntryQuery,
  limit: usize,
  position: PagePosition,
}

enum PagePosition {
  First,
  After(Cursor),
  Done,
}

impl EntryPages<'_> {
  /// # Errors
  pub async fn next_page(&mut self) -> SessionResult<Option<Vec<EntryRecord>>> {
    let cursor = match std::mem::replace(&mut self.position, PagePosition::Done) {
      PagePosition::First => None,
      PagePosition::After(cursor) => Some(cursor),
      PagePosition::Done => return Ok(None),
    };
    let page = self
      .conversation
      .entries(self.query, self.limit, cursor, self.cx)
      .await?;
    self.position = page.next.map_or(PagePosition::Done, PagePosition::After);
    Ok(Some(page.items))
  }
}

fn reach(options: ConversationAbortOptions) -> ConversationAbortReach {
  if options.background {
    ConversationAbortReach::Background
  } else {
    ConversationAbortReach::Ordinary
  }
}

#[derive(Clone)]
pub struct Conversation {
  id: ConversationId,
  core: Arc<Core>,
}

impl std::fmt::Debug for Conversation {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("Conversation")
      .field("id", &self.id)
      .finish_non_exhaustive()
  }
}

#[derive(Clone, Debug)]
pub struct CapturedContext {
  conversation: Conversation,
  bounds: Option<ContextBounds>,
}

impl CapturedContext {
  #[must_use]
  pub fn head(&self) -> Option<EntryId> {
    self
      .bounds
      .as_ref()
      .and_then(|bounds| bounds.head.as_ref().map(|head| head.id))
  }

  #[must_use]
  pub fn view(&self, cx: &Context) -> BoxFuture<'static, SessionResult<ContextView>> {
    self.conversation.core.tasks.read_captured_context(
      self.conversation.id,
      self.bounds.clone(),
      cx,
    )
  }
}

impl Conversation {
  pub(super) fn new(id: ConversationId, core: Arc<Core>) -> Self {
    Self { id, core }
  }

  pub(crate) fn core(&self) -> &Arc<Core> {
    &self.core
  }

  #[must_use]
  pub fn id(&self) -> ConversationId {
    self.id
  }

  #[must_use]
  pub fn same_session(&self, other: &Self) -> bool {
    Arc::ptr_eq(&self.core, &other.core)
  }

  #[must_use]
  pub fn agent(&self, cx: &Context) -> BoxFuture<'static, SessionResult<Agent>> {
    self.core.resolve_agent(self.id, None, cx)
  }

  /// # Errors
  #[must_use]
  pub fn configure(
    &self,
    change: AgentChange,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<()>> {
    if self.core.options.registry.snapshot().roster().is_some() {
      let touched = [
        ("tools", !matches!(change.tools, FieldChange::Keep)),
        (
          "modelTools",
          !matches!(change.model_tools, FieldChange::Keep),
        ),
        (
          "extensions",
          !matches!(change.extensions, FieldChange::Keep),
        ),
      ]
      .into_iter()
      .find_map(|(field, touched)| touched.then_some(field));
      if let Some(field) = touched {
        let rejected = RosterFixed {
          change: RosterChange::Configure(field),
        };
        return future::ready(Err(rejected.into())).boxed();
      }
    }
    let id = self.id;
    self
      .core
      .session
      .commit(
        move |tx| async move { configure(&tx, id, &change).await },
        cx,
      )
      .boxed()
  }

  pub fn submit(
    &self,
    submission: impl Into<SubmissionDraft>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<SubmissionHandle>> {
    self.core.submissions.submit(self.id, submission.into(), cx)
  }

  pub fn restart_turn(
    &self,
    notice: WriteSubmissionDraft,
    continuation: Option<(String, UserContent)>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<()>> {
    self
      .core
      .submissions
      .restart_turn(self.id, notice, continuation, cx)
  }

  pub fn submit_checked(
    &self,
    input: InputSubmissionDraft,
    preceding: Option<WriteSubmissionDraft>,
    prepare: impl FnOnce(bool, UserContent) -> BoxFuture<'static, SessionResult<UserContent>>
      + Send
      + 'static,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<SubmissionHandle>> {
    let gate = InputGate {
      prepare: Box::new(prepare),
      preceding,
    };
    self
      .core
      .submissions
      .submit_with(self.id, input.into(), Some(gate), cx)
  }

  #[must_use]
  pub fn reset(
    &self,
    handoff: Option<String>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<()>> {
    let mut entry = EntryDraft::new(RESET_ENTRY.kind());
    entry.head = Some(EntryHead::SelfEntry);
    if let Some(handoff) = handoff {
      let timestamp = match timestamp((self.core.now)()) {
        Ok(timestamp) => timestamp,
        Err(error) => return future::ready(Err(error)).boxed(),
      };
      entry.model = Some(vec![Message::User(UserMessage {
        content: UserContent::Text(handoff),
        timestamp,
      })]);
    }
    let draft = SubmissionDraft::Write(WriteSubmissionDraft {
      request_id: None,
      entry,
    });
    let submitted = self.core.submissions.submit(self.id, draft, cx);
    async move {
      submitted.await?;
      Ok(())
    }
    .boxed()
  }

  #[must_use]
  pub fn compact(
    &self,
    instructions: Option<String>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<TaskId<CompactionResult>>> {
    self.core.tasks.resume();
    let id = self.id;
    let compaction = self.core.compaction();
    let input = CompactionInput {
      reason: CompactionReason::Manual,
      instructions,
    };
    self
      .core
      .session
      .commit(
        move |tx| async move { create_compaction(&tx, &compaction, id, input, None).await },
        cx,
      )
      .boxed()
  }

  pub fn commit<T, F, Fut>(&self, change: F, cx: &Context) -> BoxFuture<'static, SessionResult<T>>
  where
    T: Send + 'static,
    F: FnOnce(Tx) -> Fut + Send + 'static,
    Fut: Future<Output = SessionResult<T>> + Send + 'static,
  {
    let scope = TransactionScope {
      conversation_id: Some(self.id),
      task_id: None,
    };
    self.core.session.commit_with(change, cx, scope).boxed()
  }

  #[must_use]
  pub fn context(
    &self,
    cx: &Context,
    options: ContextOptions,
  ) -> BoxFuture<'static, SessionResult<ContextView>> {
    read_context(&self.core.session, self.id, cx, options.at)
  }

  #[must_use]
  pub fn capture_context(
    &self,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<CapturedContext>> {
    let bounds = context_bounds(&self.core.session, self.id, cx, None);
    let conversation = self.clone();
    async move {
      Ok(CapturedContext {
        conversation,
        bounds: bounds.await?,
      })
    }
    .boxed()
  }

  #[must_use]
  pub fn entries(
    &self,
    query: ConversationEntryQuery,
    limit: usize,
    cursor: Option<Cursor>,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Page<EntryRecord>>> {
    let bounded = EntryQuery {
      conversation_id: self.id,
      min_entry_id: query.min_entry_id,
      max_entry_id: query.max_entry_id,
      order: query.order,
    };
    let storage = Arc::clone(&self.core.storage);
    let cx = cx.clone();
    self
      .core
      .session
      .read_on_line(async move {
        Ok(
          storage
            .scan_entries(&bounded, limit, cursor.as_ref(), &cx)
            .await?,
        )
      })
      .boxed()
  }

  #[must_use]
  pub fn entry_pages<'a>(
    &'a self,
    query: ConversationEntryQuery,
    limit: usize,
    cx: &'a Context,
  ) -> EntryPages<'a> {
    EntryPages {
      conversation: self,
      cx,
      query,
      limit,
      position: PagePosition::First,
    }
  }

  /// # Errors
  pub async fn history(&self, page_size: usize, cx: &Context) -> SessionResult<Vec<EntryRecord>> {
    let mut entries = super::scan_all(|cursor| {
      self.entries(ConversationEntryQuery::default(), page_size, cursor, cx)
    })
    .await?;
    entries.reverse();
    Ok(entries)
  }

  #[must_use]
  pub fn fork(
    &self,
    at: EntryId,
    options: ConversationCreateOptions,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Conversation>> {
    self.core.create(
      CreateTarget::Fork {
        parent_id: self.id,
        at,
        ownership: options.ownership,
      },
      CreateOptions {
        agent: options.agent,
        init: options.init,
      },
      cx,
    )
  }

  #[must_use]
  pub fn abort(
    &self,
    options: ConversationAbortOptions,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<()>> {
    self.core.tasks.resume();
    self
      .core
      .tasks
      .abort_conversation(
        self.id,
        reach(options),
        ConversationAbortCause::Requested,
        cx,
      )
      .boxed()
  }

  #[must_use]
  pub fn abort_unresumed(
    &self,
    options: ConversationAbortOptions,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<()>> {
    let aborted = self.core.tasks.abort_conversation(
      self.id,
      reach(options),
      ConversationAbortCause::Restart,
      cx,
    );
    self.core.tasks.resume();
    aborted.boxed()
  }

  #[must_use]
  pub fn wait_for_idle(&self, cx: &Context) -> BoxFuture<'static, SessionResult<()>> {
    self.core.tasks.resume();
    self.core.tasks.wait_for_idle(Some(self.id), cx).boxed()
  }
}

struct BoundConversation {
  id: ConversationId,
  binding: InvocationBinding,
  submissions: Submissions,
  tasks: TaskScheduler,
}

pub(crate) fn bound_conversation(
  id: ConversationId,
  binding: InvocationBinding,
  submissions: Submissions,
  tasks: TaskScheduler,
) -> Arc<dyn ConversationHandle> {
  Arc::new(BoundConversation {
    id,
    binding,
    submissions,
    tasks,
  })
}

impl ConversationHandle for BoundConversation {
  fn id(&self) -> ConversationId {
    self.id
  }

  fn submit(
    &self,
    submission: InputSubmissionDraft,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<Arc<dyn Submission>>> {
    let binding = self.binding.clone();
    let submissions = self.submissions.clone();
    let id = self.id;
    self.binding.run(cx, move |cx| {
      let submitted = submissions.submit(id, SubmissionDraft::Input(submission), cx);
      let binding = binding.clone();
      async move {
        let inner = submitted.await?;
        Ok(Arc::new(BoundSubmission { inner, binding }) as Arc<dyn Submission>)
      }
      .boxed()
    })
  }

  fn abort(
    &self,
    options: ConversationAbortOptions,
    cx: &Context,
  ) -> BoxFuture<'static, SessionResult<()>> {
    let tasks = self.tasks.clone();
    let id = self.id;
    self.binding.run(cx, move |cx| {
      tasks
        .abort_conversation(id, reach(options), ConversationAbortCause::Requested, cx)
        .boxed()
    })
  }

  fn wait_for_idle(&self, cx: &Context) -> BoxFuture<'static, SessionResult<()>> {
    let tasks = self.tasks.clone();
    let id = self.id;
    self
      .binding
      .run(cx, move |cx| tasks.wait_for_idle(Some(id), cx).boxed())
  }
}

struct BoundSubmission {
  inner: SubmissionHandle,
  binding: InvocationBinding,
}

impl Submission for BoundSubmission {
  fn id(&self) -> SubmissionId {
    self.inner.id()
  }

  fn status(&self, cx: &Context) -> BoxFuture<'static, SessionResult<SubmissionRecord>> {
    self.binding.run(cx, |cx| self.inner.status(cx))
  }

  fn wait(&self, cx: &Context) -> BoxFuture<'static, SessionResult<SettledSubmissionRecord>> {
    self.binding.run(cx, |cx| self.inner.wait(cx))
  }

  fn abort(&self, cx: &Context) -> BoxFuture<'static, SessionResult<SubmissionAbort>> {
    self.binding.run(cx, |cx| self.inner.abort(cx))
  }
}
