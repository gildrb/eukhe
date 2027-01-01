use std::future::{pending, Future};

use eukhe_ai::utils::context_tokens::model_tokenizer;
use eukhe_bend::rules::compact_deadline::{Checkpoint, Decision, Observation};
use eukhe_chord::context::{with_cancel, Context};
use eukhe_types::pi_ai::Model;

use super::{
  context_edits_without_thinking, failed, place, recovery, request_max_tokens, settle, Runtime,
  SummaryPlacement, SummaryRequest,
};
use crate::harness::types::{CompactionReason, ContextView};
use crate::session::{SessionError, SessionResult};

pub(super) struct Attempt<'a> {
  pub(super) request: &'a SummaryRequest,
  pub(super) started_at: Option<f64>,
  pub(super) reason: CompactionReason,
  pub(super) view: &'a ContextView,
  pub(super) cut: usize,
  pub(super) model: &'a Model,
}

impl Attempt<'_> {
  pub(super) async fn run<T, F: Future<Output = T>>(
    self,
    runtime: &Runtime,
    cx: &Context,
    start: impl FnOnce(Context) -> F,
  ) -> SessionResult<Option<T>> {
    let ms = self.request.max_request_ms;
    let signal = runtime.signal();
    let until = if ms > 0.0 {
      let start = match self.request.retry_started_at.or(self.started_at) {
        Some(start) => start,
        None => runtime.now()?,
      };
      Some(start + ms)
    } else {
      None
    };
    let (child, cancel) = with_cancel(cx);
    let timer = async {
      match until {
        Some(at) => runtime.sleep(at, cx).await,
        None => pending().await,
      }
    };
    let answer = tokio::select! {
      biased;
      _ = signal.cancelled() => None,
      elapsed = timer => { elapsed?; None },
      answer = async { start(child).await } => Some(answer),
    };
    let expired = match until {
      Some(at) => answer.is_none() || runtime.now()? >= at,
      None => false,
    };
    let automatic = self.reason != CompactionReason::Manual;
    if expired || signal.aborted() {
      cancel.cancel(None);
    }
    let allowance = request_max_tokens(self.request.max_tokens)?;
    let extract = if expired && automatic && !signal.aborted() {
      recovery::extract(self.view, self.cut, &model_tokenizer(self.model), allowance)
    } else {
      None
    };
    let observation = Observation {
      cancelled: signal.aborted(),
      expired,
      automatic,
      checkpoint: extract.as_ref().map(|local| Checkpoint {
        original: local.original,
        replacement: local.replacement,
        allowance,
        preserves: local.preserves,
        omissions_marked: local.omissions_marked,
      }),
    };
    match Decision::try_from(observation).map_err(SessionError::other)? {
      Decision::Cancel => return Err(SessionError::Aborted(signal.cancelled().await)),
      Decision::Proceed => return Ok(answer),
      Decision::Recover => {
        let local = extract.ok_or_else(|| SessionError::error("Missing recovery checkpoint"))?;
        place(
          runtime,
          SummaryPlacement {
            first_kept: self.request.first_kept,
            edits: context_edits_without_thinking(self.view, self.cut),
            summary: local.summary,
            typed: None,
          },
          cx,
        )
        .await?;
      }
      Decision::Fail => {
        settle(
          runtime,
          move || {
            failed(
              format!("Summarization exceeded its {}s deadline", ms / 1000.0),
              "summary_deadline",
            )
          },
          cx,
        )
        .await?;
      }
    }
    Ok(None)
  }
}
