use std::sync::Arc;

use eukhe_ai::utils::overflow::is_context_overflow;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_chord::json::{from_json, JsonError};
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::entries::{ASSISTANT_ENTRY, COMPACTION_ENTRY};
use eukhe_durable::harness::agent::resolve_settings;
use eukhe_durable::harness::types::{
  CompactionReason, CompactionResult, SubmissionDraft, WriteSubmissionDraft,
};
use eukhe_durable::harness::{
  CompactionInput, Conversation, ConversationEntryQuery, COMPACTION_TASK,
};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{
  CommitChange, CommitPublication, ConversationId, EntryDraft, EntryId, EntryRecord, LatestFork,
  TaskOutcome, TaskRecord, TaskState,
};
use eukhe_types::pi_ai::{Message, StopReason};
use eukhe_types::session::CustomMessage;
use futures::FutureExt;
use serde_json::Value;

use super::{CompactionRuntime, HostDeps};
use crate::session::context::messages::{
  create_compaction_outcome_message, CompactionOutcomeKind, CompactionOutcomeReason,
};
pub use crate::storage::OutcomesState;
use crate::storage::{v1_doc, Checkpoint};
use crate::{
  session::{OpenedSession, SessionHost},
  storage::custom_entry_draft,
};

pub const OVERFLOW_RECOVERY_FAILED: &str = "Context overflow recovery failed after one compact-and-retry attempt. Try reducing context or switching to a larger-context model.";

pub const OVERFLOW_TURN_TOO_LARGE: &str = "Auto-compaction skipped: The most recent turn alone is too large to reduce further; shrink it (e.g. clear large tool output) or switch to a larger-context model.";

static OUTCOMES_DOC: ConversationDoc<OutcomesState> = v1_doc(
  "eukhe.compaction.outcomes",
  LatestFork::Initial,
  Checkpoint::Always,
);

enum Observed {
  Settled(Settled),
  OverflowEnded {
    conversation_id: ConversationId,
    entry_id: EntryId,
  },
  Barrier(tokio::sync::oneshot::Sender<()>),
}

#[derive(Debug, PartialEq)]
struct Settled {
  conversation_id: ConversationId,
  task_id: String,
  outcome: SettledOutcome,
}

#[derive(Debug, PartialEq)]
enum SettledOutcome {
  Summarized(CompactionReason),
  Report(CompactionOutcomeReason, Problem),
}

#[derive(Debug, PartialEq)]
enum Problem {
  Skipped,
  Failed(String),
  Aborted,
}

pub(crate) fn start(
  runtime: Arc<CompactionRuntime>,
  opened: OpenedSession,
) -> futures::future::BoxFuture<'static, SessionResult<Option<crate::session::ServiceStop>>> {
  async move {
        let (events, event_rx) = tokio::sync::mpsc::unbounded_channel::<Observed>();
        let barrier_events = events.clone();
        let barrier_root = opened.root.id();
        let barrier_deps = Arc::downgrade(&runtime.deps);
        let barrier: crate::session::deps::ObserverBarrier = Arc::new(move || {
            let events = barrier_events.clone();
            let harness = barrier_deps.upgrade().and_then(|deps| deps.harness.get());
            async move {
                let Some(harness) = harness else {
                    return;
                };
                if let Err(error) = harness.conversation(barrier_root, &BACKGROUND_CONTEXT).await {
                    tracing::debug!(target: "eukhe.compaction", "observer barrier read failed: {error:#}");
                }
                let (done, settled) = tokio::sync::oneshot::channel();
                if events.send(Observed::Barrier(done)).is_ok() {
                    let _ = settled.await;
                }
            }
            .boxed()
        });
        let auto_memory = uses_harness_memory(&runtime.deps);
        let _ = runtime.deps.compaction_barrier.set(barrier);
        let listener_events = events;
        let listener_runtime = Arc::clone(&runtime);
        let commits = opened.harness.subscribe_commits(Arc::new(
            move |publication: &CommitPublication, _cx: &Context| {
                for change in &publication.changes {
                    match change {
                        CommitChange::Task(record) => match settle_of(record) {
                            Ok(Some(settled)) => {
                                let _ = listener_events.send(Observed::Settled(settled));
                            }
                            Ok(None) => {}
                            Err(error) => {
                                let task_id = record.id;
                                tracing::error!(target: "eukhe.compaction", "compaction task {task_id} does not decode: {error}");
                            }
                        },
                        CommitChange::Entry(entry) if entry.kind == ASSISTANT_ENTRY.kind() => {
                            if auto_memory && entry.model.as_deref().and_then(<[Message]>::first)
                                .and_then(Message::as_assistant)
                                .is_some_and(|message| !matches!(message.stop_reason, StopReason::Error | StopReason::Aborted))
                            {
                                listener_runtime.autorefine.note_settled_turn();
                            }
                            if overflow_ends_run(entry, publication) {
                                let _ = listener_events.send(Observed::OverflowEnded {
                                    conversation_id: entry.conversation_id,
                                    entry_id: entry.id,
                                });
                            }
                        }
                        _ => {}
                    }
                }
            },
        ))?;
        crate::session::service_task::start(&opened.harness, [commits], move |close| {
            crate::session::service_task::drain(event_rx, close, async move |event| {
                service(&runtime, event).await;
            })
        })
    }
    .boxed()
}

async fn service(runtime: &Arc<CompactionRuntime>, event: Observed) {
  let handled = match event {
    Observed::Settled(settled) => handle(runtime, settled).await,
    Observed::OverflowEnded {
      conversation_id,
      entry_id,
    } => report_overflow(runtime, conversation_id, entry_id).await,
    Observed::Barrier(done) => {
      let _ = done.send(());
      Ok(())
    }
  };
  if let Err(error) = handled {
    tracing::warn!(target: "eukhe.compaction", "compaction settle handling failed: {error:#}");
  }
}

fn overflow_ends_run(entry: &EntryRecord, publication: &CommitPublication) -> bool {
  let overflowed = entry
    .model
    .as_deref()
    .and_then(<[Message]>::first)
    .and_then(Message::as_assistant)
    .is_some_and(|message| {
      message.stop_reason == StopReason::Error && is_context_overflow(message, None)
    });
  overflowed
    && !publication.changes.iter().any(|change| {
      matches!(change, CommitChange::Task(record)
                if record.kind == COMPACTION_TASK.definition().name()
                    && !matches!(record.state, TaskState::Terminal { .. }))
    })
}

async fn current_conversation(
  deps: &HostDeps,
  conversation_id: ConversationId,
  cx: &Context,
) -> anyhow::Result<Option<Conversation>> {
  let Some(harness) = deps.harness.get() else {
    return Err(::core::convert::Into::into(anyhow::anyhow!(
      "the session is closed"
    )));
  };
  Ok(harness.conversation(conversation_id, cx).await?)
}

async fn report_overflow(
  runtime: &Arc<CompactionRuntime>,
  conversation_id: ConversationId,
  entry_id: EntryId,
) -> anyhow::Result<()> {
  let deps = &runtime.deps;
  if !resolve_settings(Some(&deps.settings.harness()))
    .compaction
    .enabled
  {
    return Ok(());
  }
  let cx = &BACKGROUND_CONTEXT;
  let Some(conversation) = current_conversation(deps, conversation_id, cx).await? else {
    return Ok(());
  };
  let recovered_once = run_compacted_for_overflow(&conversation, entry_id, cx).await?;
  let (text, kind) = if recovered_once {
    (OVERFLOW_RECOVERY_FAILED, CompactionOutcomeKind::Failed)
  } else {
    (OVERFLOW_TURN_TOO_LARGE, CompactionOutcomeKind::Skipped)
  };
  let mut row = create_compaction_outcome_message(text, CompactionOutcomeReason::Overflow, kind);
  if let Some(details) = row.details.as_mut().and_then(Value::as_object_mut) {
    details.insert("reported".to_owned(), Value::Bool(true));
  }
  outcome_row(&conversation, format!("overflow:{entry_id}"), row, cx).await
}

async fn run_compacted_for_overflow(
  conversation: &Conversation,
  entry_id: EntryId,
  cx: &Context,
) -> anyhow::Result<bool> {
  let mut pages = conversation.entry_pages(ConversationEntryQuery::default(), 64, cx);
  while let Some(entries) = pages.next_page().await? {
    for entry in entries {
      if entry.id >= entry_id {
        continue;
      }
      if crate::storage::entries::is_input_entry(&entry) {
        return Ok(false);
      }
      if COMPACTION_ENTRY
        .narrow(entry)?
        .is_some_and(|compaction| compaction.data().reason == CompactionReason::Overflow)
      {
        return Ok(true);
      }
    }
  }
  Ok(false)
}

/// # Errors
fn settle_of(record: &TaskRecord) -> Result<Option<Settled>, JsonError> {
  if record.kind != COMPACTION_TASK.definition().name() {
    return Ok(None);
  }
  let TaskState::Terminal { outcome } = &record.state else {
    return Ok(None);
  };
  let input: CompactionInput = from_json(&record.input)?;
  let settled = |outcome| Settled {
    conversation_id: record.conversation_id,
    task_id: record.id.to_string(),
    outcome,
  };
  let problem = match outcome {
    TaskOutcome::Completed { result } => {
      let result: CompactionResult = from_json(result)?;
      if result.entry_id.is_some() || result.submission_id.is_some() {
        return Ok(Some(settled(SettledOutcome::Summarized(input.reason))));
      }
      Problem::Skipped
    }
    TaskOutcome::Failed { error, .. } | TaskOutcome::Faulted { error } => {
      Problem::Failed(error.message.clone())
    }
    TaskOutcome::Aborted { .. } => Problem::Aborted,
    TaskOutcome::Orphaned { .. } => return Ok(None),
  };
  if input.reason == CompactionReason::Manual {
    return Ok(None);
  }
  let reason = if input.reason == CompactionReason::Threshold {
    CompactionOutcomeReason::Threshold
  } else {
    CompactionOutcomeReason::Overflow
  };
  Ok(Some(settled(SettledOutcome::Report(reason, problem))))
}

async fn handle(runtime: &Arc<CompactionRuntime>, event: Settled) -> anyhow::Result<()> {
  let deps = &runtime.deps;
  let cx = &BACKGROUND_CONTEXT;
  let Some(conversation) = current_conversation(deps, event.conversation_id, cx).await? else {
    return Ok(());
  };
  match event.outcome {
    SettledOutcome::Summarized(reason) => {
      notice_surviving_kernel(deps, &conversation, cx).await;
      if reason != CompactionReason::Manual && uses_harness_memory(deps) {
        runtime.autorefine.arm();
        let arming = Arc::clone(runtime);
        tokio::spawn(async move {
          while conversation.wait_for_idle(cx).await.is_ok() {
            match super::autorefine::consume(&arming, &conversation, cx).await {
              Ok(super::autorefine::Consumed::Busy) => {}
              Ok(super::autorefine::Consumed::Settled) => break,
              Err(error) => {
                tracing::warn!(target: "eukhe.compaction", "compact auto-refine failed: {error:#}");
                break;
              }
            }
          }
        });
      }
      Ok(())
    }
    SettledOutcome::Report(reason, problem) => {
      let row = match problem {
        Problem::Skipped => create_compaction_outcome_message(
          &format!(
            "Auto-compaction skipped: {}",
            skip_message(&conversation, cx).await
          ),
          reason,
          CompactionOutcomeKind::Skipped,
        ),
        Problem::Failed(message) => create_compaction_outcome_message(
          &format!("Auto-compaction failed: {message}"),
          reason,
          CompactionOutcomeKind::Failed,
        ),
        Problem::Aborted => create_compaction_outcome_message(
          "Compaction cancelled",
          reason,
          CompactionOutcomeKind::Cancelled,
        ),
      };
      outcome_row(&conversation, event.task_id, row, cx).await
    }
  }
}

async fn skip_message(conversation: &Conversation, cx: &Context) -> &'static str {
  conversation
    .context(cx, eukhe_durable::harness::types::ContextOptions::default())
    .await
    .ok()
    .filter(
      |view| matches!(view.entries.last(), Some(entry) if entry.kind == COMPACTION_ENTRY.kind()),
    )
    .map_or(
      "Session is too short to compact -- try again once it grows",
      |_| "Already compacted",
    )
}

async fn outcome_row(
  conversation: &Conversation,
  task_id: String,
  row: CustomMessage,
  cx: &Context,
) -> anyhow::Result<()> {
  let draft_entry = row_draft(row)?;
  crate::storage::append_recorded_entry(conversation, &OUTCOMES_DOC, task_id, draft_entry, cx).await
}

async fn notice_surviving_kernel(deps: &HostDeps, conversation: &Conversation, cx: &Context) {
  let Some(pool) = deps.rlm_kernels.get().and_then(std::sync::Weak::upgrade) else {
    return;
  };
  let Some(kernel) = pool.existing(conversation.id()) else {
    return;
  };
  let Some(content) = super::ipython_state::capture_notice_content(&kernel.provisioner).await
  else {
    return;
  };
  let Ok(draft) = row_draft(super::ipython_state::notice_message(content)) else {
    return;
  };
  if let Err(error) = conversation
    .submit(
      SubmissionDraft::Write(WriteSubmissionDraft {
        request_id: None,
        entry: draft,
      }),
      cx,
    )
    .await
  {
    tracing::warn!(target: "eukhe.compaction", "ipython_state notice not delivered: {error:#}");
  }
}

fn row_draft(row: CustomMessage) -> anyhow::Result<EntryDraft> {
  let content = serde_json::from_value(serde_json::to_value(row.content)?)?;
  Ok(custom_entry_draft(
    row.custom_type,
    content,
    row.display,
    row.details,
    row.timestamp,
  )?)
}

fn uses_harness_memory(deps: &HostDeps) -> bool {
  deps.host == SessionHost::Resident && deps.memory.is_none() && deps.role.is_root()
}

#[cfg(test)]
#[path = "observer_tests.rs"]
mod tests;
