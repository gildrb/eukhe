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
  match verdict {
    Verdict::Launch => Ok(Send::Go),
    Verdict::Interrupt => Ok(Send::Interrupted),
    Verdict::Abandon => Ok(Send::Unsent),
    Verdict::Skip | Verdict::Adopt | Verdict::Settled => Err(SessionError::error(
      "A provider request is sent, interrupted or unsent at a restart",
    )),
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
    match (mode, dedups) {
      (Mode::Stop, _) => Self::Stopped,
      (Mode::Resume, false) => Self::Undeclared,
      (Mode::Resume, true) => Self::Capped,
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
  let what = match key.and_then(|key| runtime.lost_request_cost(key)) {
    Some(held) => format!(
      "{why}. Up to {} stays counted until its usage is known.",
      dollars(held)
    ),
    None => format!("{why}."),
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
mod tests {
  use super::*;

  #[test]
  fn a_deduplicated_request_goes_out_again_at_most_its_resends() {
    let sent = |sends, resends| decide(sends, true, resends, Mode::Resume).unwrap();
    assert_eq!(
      [sent(0, 2), sent(1, 2), sent(2, 2), sent(3, 2), sent(4, 2)],
      [
        Send::Go,
        Send::Go,
        Send::Go,
        Send::Interrupted,
        Send::Interrupted
      ]
    );
    assert_eq!(
      [sent(0, 0), sent(1, 0), sent(1, 5), sent(6, 5)],
      [Send::Go, Send::Interrupted, Send::Go, Send::Interrupted]
    );
  }

  #[test]
  fn an_undeclared_request_goes_out_once() {
    let sent = |sends, resends| decide(sends, false, resends, Mode::Resume).unwrap();
    assert_eq!(
      [sent(0, 2), sent(1, 2), sent(1, 9), sent(2, 9)],
      [
        Send::Go,
        Send::Interrupted,
        Send::Interrupted,
        Send::Interrupted
      ]
    );
  }

  #[test]
  fn a_stopped_run_sends_nothing() {
    for dedups in [false, true] {
      let stopped = |sends, resends| decide(sends, dedups, resends, Mode::Stop).unwrap();
      assert_eq!(
        [stopped(0, 2), stopped(1, 2), stopped(3, 2), stopped(1, 0)],
        [
          Send::Unsent,
          Send::Interrupted,
          Send::Interrupted,
          Send::Interrupted
        ]
      );
    }
  }

  #[test]
  fn one_key_per_request() {
    let task = TaskId::from_number(7);
    let first = key("session-a", task, 1);
    assert_eq!(first, key("session-a", task, 1));
    let others = [
      key("session-a", task, 2),
      key("session-a", TaskId::from_number(8), 1),
      key("session-b", task, 1),
    ];
    assert!(others.iter().all(|other| *other != first), "{others:?}");
  }
}
