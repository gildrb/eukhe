use eukhe_bend::rules::once::{self, Dedup, Mode, Policy, Record, Seen, Verdict};
use eukhe_chord::context::Context;
use eukhe_chord::json::to_json;
use eukhe_types::budget::dollars;

use super::{
  end_failed_run, failed, live_generation, queue_modes, GenerationCheckpoint, Next, Runtime,
};
use crate::harness::effects::{note_unknown, EffectKind, UnknownCause, UnknownEffect};
use crate::harness::inbox::prepare_boundary;
use crate::harness::live::run::convert_partial;
use crate::harness::live::LIVE_DOC;
use crate::session::{SessionError, SessionResult};
use crate::types::{SubmissionSettlement, TaskId};

pub const IDEMPOTENCY_KEY_HEADER: &str = "Idempotency-Key";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Send {
  Go,
  Interrupted,
  Unsent,
}

/// # Errors
pub(super) fn decide(sends: u32, dedups: bool, resends: u32, mode: Mode) -> SessionResult<Send> {
  let journal = std::iter::once(Record::Intended).chain((0..sends).map(|_| Record::Started));
  let dedup = if dedups {
    Dedup::Lasting
  } else {
    Dedup::Undeclared
  };
  let policy = Policy::Keyed {
    dedup,
    cap: resends,
  };
  let (_, verdict) = once::restart(journal, mode, policy, Seen::Dark);
  if verdict == Verdict::Launch {
    Ok(Send::Go)
  } else if verdict == Verdict::Interrupt {
    Ok(Send::Interrupted)
  } else if verdict == Verdict::Abandon {
    Ok(Send::Unsent)
  } else {
    Err(SessionError::error(
      "A provider request is sent, interrupted or unsent at a restart",
    ))
  }
}

pub(super) fn key(provider_session: &str, task: TaskId, attempt: u64) -> String {
  once::key(provider_session, &format!("request:{task}:{attempt}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cut {
  Undeclared,
  Capped,
  Stopped,
}

impl Cut {
  pub(super) fn of(mode: Mode, dedups: bool) -> Self {
    if mode == Mode::Stop {
      Self::Stopped
    } else if dedups {
      Self::Capped
    } else {
      Self::Undeclared
    }
  }
}

fn unknown(
  runtime: &Runtime,
  attempt: u64,
  model: &str,
  key: Option<&str>,
  cut: Cut,
) -> SessionResult<UnknownEffect> {
  let (why, cause) = match cut {
    Cut::Undeclared => (
      format!("Model request to {model} cut by a crash, not resent (no deduplication declared)"),
      UnknownCause::NoDedup,
    ),
    Cut::Capped => (
      format!("Model request to {model} cut by a crash, not resent (resend limit reached)"),
      UnknownCause::ResendsSpent,
    ),
    Cut::Stopped => (
      format!("Model request to {model} cut by a stop"),
      UnknownCause::RunStopped,
    ),
  };
  let what = if let Some(held) = key.and_then(|key| runtime.lost_request_cost(key)) {
    format!(
      "{why}. Up to {} stays counted until its usage is known.",
      dollars(held)
    )
  } else {
    format!("{why}.")
  };
  Ok(UnknownEffect {
    id: format!("request:{}:{attempt}", runtime.task_id()),
    kind: EffectKind::Request,
    what,
    at: runtime.now()?,
    cause: Some(cause),
    settled_run: None,
    resolution: None,
  })
}

/// # Errors
pub(super) fn cut_by_stop(
  runtime: &Runtime,
  attempt: u64,
  model: &str,
  key: Option<&str>,
  sends: u32,
) -> SessionResult<Option<UnknownEffect>> {
  match decide(sends, false, runtime.settings().request_resends, Mode::Stop)? {
    Send::Interrupted => unknown(runtime, attempt, model, key, Cut::Stopped).map(Some),
    Send::Go | Send::Unsent => Ok(None),
  }
}

pub(super) async fn go_on_interrupted(
  runtime: &Runtime,
  attempt: u64,
  model: &str,
  key: Option<&str>,
  cut: Cut,
  next: GenerationCheckpoint,
  cx: &Context,
) -> SessionResult<()> {
  let effect = unknown(runtime, attempt, model, key, cut)?;
  let conversation_id = runtime.conversation_id();
  runtime
    .commit(
      move |tx, _current| async move {
        note_unknown(&tx, conversation_id, &effect).await?;
        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
        convert_partial(&tx, &live, conversation_id).await?;
        live.set("generation", to_json(&live_generation(attempt + 1))?)?;
        Ok(Some(Next::Running { checkpoint: next }))
      },
      cx,
    )
    .await
}

pub(super) async fn fail_interrupted(
  runtime: &Runtime,
  attempt: u64,
  model: &str,
  key: Option<&str>,
  cut: Cut,
  cx: &Context,
) -> SessionResult<()> {
  let text = format!(
    "The model request to {model} was cut by a restart {attempt} times in a row and was \
         not sent again (retry.maxRetries): its reply is unknown, and the run ended."
  );
  let effect = unknown(runtime, attempt, model, key, cut)?;
  let conversation_id = runtime.conversation_id();
  let commit_runtime = runtime.clone();
  runtime
    .commit(
      move |tx, _current| async move {
        let runtime = commit_runtime;
        let boundary = prepare_boundary(&tx, conversation_id, queue_modes(&runtime)).await?;
        let live = tx.doc(&LIVE_DOC, conversation_id).await?;
        note_unknown(&tx, conversation_id, &effect).await?;
        convert_partial(&tx, &live, conversation_id).await?;
        end_failed_run(
          &tx,
          &runtime,
          &live,
          boundary,
          &SubmissionSettlement::Unanswered {
            reason: "request_interrupted".to_owned(),
            detail: Some(to_json(&text)?),
          },
        )
        .await?;
        failed(text, "request_interrupted").map(Some)
      },
      cx,
    )
    .await
}

#[cfg(test)]
#[path = "resend_tests.rs"]
mod tests;
