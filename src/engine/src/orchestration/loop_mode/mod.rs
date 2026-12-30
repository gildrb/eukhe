mod args;
mod docs;
mod drive;
mod hooks;
mod observer;
mod watch;

#[cfg(test)]
pub(crate) mod tests;

use std::sync::Arc;

use eukhe_bend::rules::loop_mode::{verdict, LoopAct};
use eukhe_chord::context::Context;
use eukhe_durable::harness::define::define_extension;
use eukhe_durable::harness::types::Extension;
use eukhe_durable::harness::{Conversation, Harness, InboxItem, InboxState, INBOX_DOC};
use eukhe_durable::session::{SessionError, SessionResult};
use eukhe_durable::types::{ConversationId, DocumentReader};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::loop_mode::LoopStatus;

pub use self::docs::{LoopDoc, LOOP_MODE_DOC};
pub use self::watch::{watch_loop_updates, LoopUpdates};

use self::args::{parse_loop_command, resolve_condition, status_message, LoopCommand};
use self::drive::{decide, Facts, Input, LoopHost, Mode};
use crate::acceptance::ModelJudge;
use crate::orchestration::autonomous::config::{now_millis, ShellGateRunner};
use crate::orchestration::autonomous::{open_doc, read_doc, write_doc};
use crate::session::HostDeps;

pub const LOOP_EXTENSION: &str = "eukhe.loop";

pub const LOOP_NOTICE_CUSTOM_TYPE: &str = "eukhe.loop";

fn loop_funded(deps: &HostDeps) -> Arc<dyn Fn() -> bool + Send + Sync> {
  let budget = Arc::clone(&deps.budget);
  Arc::new(move || budget.funds_turn())
}

#[must_use]
pub fn extension(deps: &Arc<HostDeps>) -> Arc<Extension> {
  let host = host_of(deps);
  observer::install(deps, &host);
  define_extension(Extension {
    name: LOOP_EXTENSION.to_owned(),
    hooks: vec![hooks::generation_hooks(&host)],
    ..Extension::default()
  })
}

fn host_of(deps: &Arc<HostDeps>) -> LoopHost {
  LoopHost {
    harness: deps.harness.clone(),
    gates: Arc::new(ShellGateRunner::new(deps.cwd.clone())),
    settings: Arc::clone(&deps.settings),
    judge: Arc::new(ModelJudge {
      harness: deps.harness.clone(),
      models: deps.models.clone(),
    }),
    cwd: deps.cwd.clone(),
    funded: loop_funded(deps),
  }
}

/// # Errors
pub async fn loop_status(
  reader: &(impl DocumentReader + ?Sized),
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<LoopStatus> {
  let doc = read_doc(reader, &LOOP_MODE_DOC, conversation_id, cx)
    .await?
    .unwrap_or_default();
  status_of(&doc)
}

fn status_of(doc: &LoopDoc) -> SessionResult<LoopStatus> {
  let last_verdict = doc
    .state
    .condition
    .as_ref()
    .zip(doc.state.last_check.as_ref())
    .map(|(condition, check)| verdict(condition, check.evidence))
    .transpose()
    .map_err(|error| SessionError::error(format!("the loop's verdict failed: {error}")))?;
  Ok(LoopStatus {
    state: doc.state.clone(),
    limit: doc.limit,
    started_at_ms: doc.started_at_ms,
    verdict: last_verdict,
    message: doc.message.clone(),
  })
}

#[derive(Debug, thiserror::Error)]
pub enum LoopCommandError {
  #[error("{0}")]
  Args(String),
  #[error(transparent)]
  Session(#[from] SessionError),
  #[error(transparent)]
  Budget(#[from] crate::budget::RunError),
  #[error("the budget ledger call did not finish: {0}")]
  BudgetTask(#[from] tokio::task::JoinError),
}

async fn withdraw_queued_iterations(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<()> {
  let inbox: InboxState = read_doc(harness, &INBOX_DOC, conversation_id, cx)
    .await?
    .unwrap_or_default();
  for item in inbox.items {
    let queued = match &item {
      InboxItem::Steer { origin, .. } | InboxItem::FollowUp { origin, .. } => {
        matches!(origin, InputOrigin::Loop { .. })
      }
      InboxItem::Write { .. } => false,
    };
    if queued {
      harness
        .abort_submission(item.id(), Some(conversation_id), cx)
        .await?;
    }
  }
  Ok(())
}

/// # Errors
pub(crate) async fn execute_loop_command(
  deps: &Arc<HostDeps>,
  conversation: &Conversation,
  args: &str,
  cx: &Context,
) -> Result<String, LoopCommandError> {
  let host = host_of(deps);
  let harness = host.harness.require()?;
  let input = match parse_loop_command(args).map_err(LoopCommandError::Args)? {
    LoopCommand::Status => {
      let doc = read_doc(&harness, &LOOP_MODE_DOC, conversation.id(), cx)
        .await?
        .unwrap_or_default();
      return Ok(status_message(&doc, now_millis()));
    }
    LoopCommand::Stop => Input::Stop,
    LoopCommand::Enter {
      limit,
      condition,
      prompt,
    } => {
      let (condition, prompt) = if let Some(arg) = condition {
        {
          // Only an unquoted first word is looked up; a word
          // of a stated condition is looked up, never run.
          let found = !arg.quoted && host.resolves(&arg.word).await;
          let (condition, prompt) =
            resolve_condition(&arg, prompt, found).map_err(LoopCommandError::Args)?;
          (Some(condition), prompt)
        }
      } else {
        (None, prompt)
      };
      Input::Enter {
        limit,
        condition,
        prompt,
      }
    }
  };
  let entering = matches!(input, Input::Enter { .. });
  let facts = host
    .facts(&harness, conversation.id(), Mode::Idle, cx)
    .await?;
  let (doc, act) = decide(conversation, input, facts, Mode::Idle, false, cx).await?;
  match act {
    LoopAct::Rest if !doc.state.phase.is_on() => {
      return Ok("Loop mode is not enabled.".to_owned());
    }
    LoopAct::Submit { iteration, text } => {
      if entering {
        let gate = Arc::clone(&deps.budget);
        tokio::task::spawn_blocking(move || {
          gate.start_run(crate::budget::RunStart {
            kind: eukhe_types::budget::RunKind::Loop,
            ..crate::budget::RunStart::default()
          })
        })
        .await??;
      }
      host.start(conversation, &doc, iteration, text, cx).await?;
    }
    LoopAct::Report(_) => {
      withdraw_queued_iterations(&harness, conversation.id(), cx).await?;
    }
    LoopAct::Rest
    | LoopAct::Adopt { .. }
    | LoopAct::Judge { .. }
    | LoopAct::Resume { .. }
    | LoopAct::Defer => {}
  }
  Ok(
    doc
      .message
      .unwrap_or_else(|| "Loop mode disabled.".to_owned()),
  )
}

async fn pending_loop(
  harness: &Harness,
  conversation_id: ConversationId,
  cx: &Context,
) -> SessionResult<Option<LoopDoc>> {
  Ok(
    read_doc(harness, &LOOP_MODE_DOC, conversation_id, cx)
      .await?
      .filter(LoopDoc::pending),
  )
}

/// # Errors
pub async fn interrupt_loop(
  harness: &Harness,
  conversation: &Conversation,
  cx: &Context,
) -> SessionResult<()> {
  if pending_loop(harness, conversation.id(), cx)
    .await?
    .is_some()
  {
    let facts = Facts {
      blocked: false,
      funded: true,
    };
    decide(conversation, Input::Abort, facts, Mode::Idle, true, cx).await?;
  }
  Ok(())
}

/// # Errors
pub async fn hold_loop_for_compaction(
  harness: &Harness,
  conversation: &Conversation,
  cx: &Context,
) -> SessionResult<bool> {
  let conversation_id = conversation.id();
  if pending_loop(harness, conversation_id, cx).await?.is_none() {
    return Ok(false);
  }
  conversation
    .commit(
      move |tx| async move {
        let (draft, mut doc) = open_doc(&tx, &LOOP_MODE_DOC, conversation_id).await?;
        let held = doc.pending();
        if held && !doc.held {
          doc.held = true;
          write_doc(&draft, &doc)?;
        }
        Ok(held)
      },
      cx,
    )
    .await
}

/// # Errors
pub async fn resume_loop_after_compaction(
  deps: &Arc<HostDeps>,
  conversation: &Conversation,
  cx: &Context,
) -> SessionResult<()> {
  let conversation_id = conversation.id();
  let released = conversation
    .commit(
      move |tx| async move {
        let (draft, mut doc) = open_doc(&tx, &LOOP_MODE_DOC, conversation_id).await?;
        if !doc.held {
          return Ok(false);
        }
        doc.held = false;
        doc.resends += 1;
        doc.yield_record = None;
        doc.adopted = None;
        write_doc(&draft, &doc)?;
        Ok(true)
      },
      cx,
    )
    .await?;
  if released {
    host_of(deps)
      .drive(conversation, Input::TakeUp, Mode::Idle, None, cx)
      .await?;
  }
  Ok(())
}
