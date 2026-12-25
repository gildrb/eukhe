use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::models::Models;
use eukhe_ai::utils::overflow::is_context_overflow;
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_chord::json::{from_json, JsonError, JsonValue};
use eukhe_durable::documents::ConversationDoc;
use eukhe_durable::entries::ASSISTANT_ENTRY;
use eukhe_durable::harness::define::define_extension;
use eukhe_durable::harness::types::Extension;
use eukhe_durable::harness::{Conversation, ConversationEntryQuery, LiveState, LIVE_DOC};
use eukhe_durable::session::SessionResult;
use eukhe_durable::types::{
  CommitChange, CommitPublication, ConversationId, DocumentCommitChange, EntryId, EntryRecord,
  LatestFork, TaskId,
};
use eukhe_types::pi_ai::{AssistantMessage, Message, StopReason, UserContent};
use futures::FutureExt;

use super::{custom_entry_draft, v1_doc, Checkpoint, HostDeps, OpenedSession, ServiceStop};
use crate::durable::messages::{provider_retry_outcome_text, PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE};
use crate::durable::models::provider::final_error_of;

pub use crate::durable::OutcomesState;

/// The extension name.
pub const RETRY_OUTCOME_EXTENSION: &str = "eukhe.retry_outcome";

/// The faux test provider's queue exhaustion (no provider failure: the
/// disclosure gate excludes it).
const FAUX_QUEUE_EXHAUSTED: &str = "No more faux responses queued";

static OUTCOMES_DOC: ConversationDoc<OutcomesState> = v1_doc(
  "eukhe.provider_retry.outcomes",
  LatestFork::Initial,
  Checkpoint::Always,
);

/// One episode end the observer services.
#[derive(Debug, PartialEq)]
enum Observed {
  Ended {
    conversation_id: ConversationId,
    entry_id: EntryId,
    message: Box<AssistantMessage>,
  },
}

/// The `eukhe.retry_outcome` extension of a session: no hooks, only the
/// post-commit observer started at open.
#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  deps.add_service(Box::new(start));
  define_extension(Extension::named(RETRY_OUTCOME_EXTENSION))
}

/// Start the observer on the opened session; the stop unsubscribes and
/// ends the service task (servicing the facts already queued).
fn start(
  opened: OpenedSession,
) -> futures::future::BoxFuture<'static, SessionResult<Option<ServiceStop>>> {
  async move {
        let (events, event_rx) = tokio::sync::mpsc::unbounded_channel::<Observed>();
        let episodes: Mutex<Episodes> = Mutex::default();
        let commits = opened.harness.subscribe_commits(Arc::new(
            move |publication: &CommitPublication, _cx: &Context| {
                let observed = episodes
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .observe(publication);
                match observed {
                    Ok(ended) => {
                        for observed in ended {
                            let _ = events.send(observed);
                        }
                    }
                    Err(error) => {
                        let seq = publication.seq.get();
                        tracing::error!(target: "eukhe.retry_outcome", "commit {seq}: pi.live does not decode, retry episodes unobserved: {error}");
                    }
                }
            },
        ))?;
        let harness = opened.harness.clone();
        let models = opened.deps.models.clone();
        crate::durable::service_task::start(&opened.harness, [commits], move |close| {
            crate::durable::service_task::drain(event_rx, close, async move |event| {
                service(&harness, &models, event).await;
            })
        })
    }
    .boxed()
}

/// The provider failure episodes the observer follows across commits: per
/// conversation with a retry scheduled, the run that scheduled it. An
/// episode ends on the assistant entry of a commit that schedules no
/// retry, or without one when its run ends (an abort during the backoff,
/// a run failed outside the provider), so the map holds only running
/// episodes.
#[derive(Debug, Default)]
struct Episodes {
  retrying: HashMap<ConversationId, TaskId>,
}

impl Episodes {
  /// The episode ends `publication` commits, then the episodes whose run
  /// it ends.
  ///
  /// # Errors
  ///
  /// A committed `pi.live` revision does not decode as [`LiveState`].
  fn observe(&mut self, publication: &CommitPublication) -> Result<Vec<Observed>, JsonError> {
    let mut ended = Vec::new();
    for change in &publication.changes {
      let CommitChange::Entry(entry) = change else {
        continue;
      };
      ended.extend(self.episode_end(entry, publication)?);
    }
    let mut finished = Vec::new();
    for (&conversation_id, &run) in &self.retrying {
      let still_running = match committed_live(conversation_id, publication)? {
        LiveChange::Untouched => true,
        LiveChange::Retired => false,
        LiveChange::Revised(live) => live.run.is_some_and(|live_run| live_run.task_id == run),
      };
      if !still_running {
        finished.push(conversation_id);
      }
    }
    for conversation_id in finished {
      self.retrying.remove(&conversation_id);
    }
    Ok(ended)
  }

  /// The episode end `entry` stands for, when it is an assistant entry
  /// whose commit schedules no retry: a provider failure (gated like the
  /// old disclosure), or a settled answer after a scheduled retry.
  fn episode_end(
    &mut self,
    entry: &EntryRecord,
    publication: &CommitPublication,
  ) -> Result<Option<Observed>, JsonError> {
    let Some(message) = assistant_message(entry) else {
      return Ok(None);
    };
    if let LiveChange::Revised(live) = committed_live(entry.conversation_id, publication)? {
      // pi-durable commits the failed attempt with its scheduled retry.
      if let (Some(run), Some(_)) = (
        live.run,
        live.generation.and_then(|generation| generation.retry),
      ) {
        self.retrying.insert(entry.conversation_id, run.task_id);
        return Ok(None);
      }
    }
    let was_retrying = self.retrying.remove(&entry.conversation_id).is_some();
    let reported = match message.stop_reason {
      // Overflow recovery reports through the compaction rows.
      StopReason::Error => !is_context_overflow(message, None),
      StopReason::Aborted => false,
      StopReason::Stop
      | StopReason::Length
      | StopReason::ToolUse
      | StopReason::Pending
      | StopReason::Deferred => was_retrying,
    };
    Ok(reported.then(|| Observed::Ended {
      conversation_id: entry.conversation_id,
      entry_id: entry.id,
      message: Box::new(message.clone()),
    }))
  }
}

fn assistant_message(entry: &EntryRecord) -> Option<&AssistantMessage> {
  entry
    .model
    .as_deref()
    .and_then(<[Message]>::first)
    .and_then(Message::as_assistant)
    .filter(|_| entry.kind == ASSISTANT_ENTRY.kind())
}

/// What one commit did to a conversation's `pi.live` document.
#[derive(Debug)]
enum LiveChange {
  /// The commit leaves it as it was.
  Untouched,
  /// The commit retired it.
  Retired,
  /// The commit's revision.
  Revised(Box<LiveState>),
}

/// What `publication` did to the `pi.live` document of `conversation_id`.
///
/// # Errors
///
/// The committed revision does not decode as [`LiveState`].
fn committed_live(
  conversation_id: ConversationId,
  publication: &CommitPublication,
) -> Result<LiveChange, JsonError> {
  for change in &publication.changes {
    let CommitChange::Document(DocumentCommitChange::Document {
      record,
      conversation_id: Some(owner),
      value,
      ..
    }) = change
    else {
      continue;
    };
    if record.kind != LIVE_DOC.definition().kind || *owner != conversation_id {
      continue;
    }
    return Ok(match value {
      Some(value) => {
        LiveChange::Revised(Box::new(from_json(&JsonValue::Object(Arc::clone(value)))?))
      }
      None => LiveChange::Retired,
    });
  }
  Ok(LiveChange::Untouched)
}

/// Service one episode end; a failure is logged (the row is a disclosure,
/// never a reason to fail the session).
async fn service(harness: &eukhe_durable::harness::Harness, models: &Models, event: Observed) {
  let Observed::Ended {
    conversation_id,
    entry_id,
    message,
  } = event;
  let cx = BACKGROUND_CONTEXT.clone();
  let handled = async {
    let Some(conversation) = harness.conversation(conversation_id, &cx).await? else {
      return Ok(());
    };
    let Some(row) = outcome_row(&conversation, entry_id, &message, &cx).await? else {
      return Ok(());
    };
    // The provider's display name, for the row's next step.
    let provider = models.get_provider(message.provider.as_str()).map_or_else(
      || message.provider.as_str().to_owned(),
      |provider| provider.name.clone(),
    );
    record_row(&conversation, entry_id, row, &provider, &cx).await
  };
  if let Err(error) = handled.await {
    tracing::warn!(target: "eukhe.retry_outcome", "provider retry outcome row failed: {error:#}");
  }
}

/// Count the consecutive failed attempts before the ending, newest first.
async fn outcome_row(
  conversation: &Conversation,
  entry_id: EntryId,
  ending: &AssistantMessage,
  cx: &Context,
) -> anyhow::Result<Option<RetryRow>> {
  let mut history = RetryHistory::new(ending);
  let mut pages = conversation.entry_pages(
    ConversationEntryQuery {
      max_entry_id: Some(entry_id),
      ..ConversationEntryQuery::default()
    },
    16,
    cx,
  );
  'history: while let Some(entries) = pages.next_page().await? {
    for entry in entries.into_iter().filter(|entry| entry.id < entry_id) {
      let Some(message) =
        assistant_message(&entry).filter(|message| message.stop_reason == StopReason::Error)
      else {
        break 'history;
      };
      history = history.with_attempt(message);
    }
  }
  Ok(history.finish())
}

/// Only the newest failure contributes text. Older attempts still count across pages.
struct RetryHistory<'a> {
  failure: Option<&'a AssistantMessage>,
  row: Option<RetryRow>,
}

impl<'a> RetryHistory<'a> {
  fn new(ending: &'a AssistantMessage) -> Self {
    Self {
      failure: (ending.stop_reason == StopReason::Error).then_some(ending),
      row: None,
    }
  }

  fn with_attempt(mut self, failed: &AssistantMessage) -> Self {
    let row = self.row.get_or_insert_with(|| RetryRow {
      success: self.failure.is_none(),
      attempts: 0,
      error: final_error_of(self.failure.unwrap_or(failed)).to_owned(),
    });
    row.attempts = row.attempts.saturating_add(1);
    self
  }

  fn finish(self) -> Option<RetryRow> {
    self.row.or_else(|| {
      self
        .failure
        .filter(|message| is_provider_failure(message))
        .map(|message| RetryRow {
          success: false,
          attempts: 0,
          error: final_error_of(message).to_owned(),
        })
    })
  }
}

/// One episode verdict.
struct RetryRow {
  success: bool,
  attempts: u32,
  error: String,
}

/// Whether a failed message carries the provider stream failure diagnostic
/// (the disclosure gate): agent-lifecycle failures and the
/// faux queue exhaustion carry none.
fn is_provider_failure(message: &AssistantMessage) -> bool {
  let faux_exhausted = message.provider.as_str() == "faux"
    && message.error_message.as_deref() == Some(FAUX_QUEUE_EXHAUSTED);
  !faux_exhausted
    && message.diagnostics.as_ref().is_some_and(|diagnostics| {
      diagnostics.iter().any(|diagnostic| {
        diagnostic.kind.as_str() == "provider_stream_failure" && diagnostic.details.is_some()
      })
    })
}

/// Append the row once per ending entry: the outcomes document records the
/// entry in the same commit, so a replayed observation cannot double-write.
async fn record_row(
  conversation: &Conversation,
  entry_id: EntryId,
  row: RetryRow,
  provider: &str,
  cx: &Context,
) -> anyhow::Result<()> {
  let content = provider_retry_outcome_text(row.success, row.attempts, &row.error);
  let draft_entry = custom_entry_draft(
    PROVIDER_RETRY_OUTCOME_CUSTOM_TYPE,
    UserContent::Text(content),
    true,
    Some(serde_json::json!({
        "success": row.success,
        "attempts": row.attempts,
        "finalError": row.error,
        "provider": provider,
    })),
    crate::durable::rlm::now_millis(),
  )?;
  let key = entry_id.to_string();
  crate::durable::append_recorded_entry(conversation, &OUTCOMES_DOC, key, draft_entry, cx).await
}

#[cfg(test)]
#[path = "retry_outcome_tests.rs"]
mod tests;
