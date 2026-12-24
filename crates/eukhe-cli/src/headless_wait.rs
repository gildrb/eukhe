use std::pin::pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eukhe_bend::rules::headless::{settle, RunEnd, Settle, SettleFacts, Unanswered};
use eukhe_chord::context::Context;
use eukhe_core::durable::pending::{pending_work, PendingWork};
use eukhe_core::durable::rlm::kernel_background_jobs_settled;
use eukhe_durable::harness::{watch_events, AgentEvent, AgentEventStream, Conversation};
use eukhe_durable::session::SessionError;
use eukhe_durable::types::SubmissionId;
use futures::FutureExt;
use tokio::sync::Notify;

use crate::headless_session::HeadlessSession;

#[derive(Debug, thiserror::Error)]
pub(crate) enum HeadlessWaitError {
  #[error("{0:#}")]
  Session(#[from] SessionError),
  #[error("{0}")]
  Core(#[from] eukhe_bend::Error),
  #[error("the session's budget could not be read: {0}")]
  BudgetReport(#[source] tokio::task::JoinError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Settled {
  Quiescent,
  GaveUp {
    work: PendingWork,
    limit: Limit,
    busy: bool,
    unknown: bool,
  },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Limit {
  Wait,
  BudgetDeadline,
}

#[derive(Default)]
struct Seen {
  changed: Notify,
  last_run: Mutex<Option<Vec<SubmissionId>>>,
}

pub(crate) struct RunWatch {
  stream: AgentEventStream,
  seen: Arc<Seen>,
}

impl RunWatch {
  /// # Errors
  pub(crate) async fn start(
    opened: &HeadlessSession,
    conversation: &Conversation,
    cx: &Context,
  ) -> Result<Self, HeadlessWaitError> {
    let stream = watch_events(opened.session.harness(), conversation.id(), cx).await?;
    let seen = Arc::new(Seen::default());
    let listener = Arc::clone(&seen);
    stream.start(Arc::new(move |batch, _cx| {
      let ended = batch.iter().rev().find_map(|event| {
        if let AgentEvent::RunEnd { inputs } = event {
          Some(inputs.clone())
        } else {
          None
        }
      });
      if let Some(inputs) = ended {
        *listener
          .last_run
          .lock()
          .unwrap_or_else(PoisonError::into_inner) = Some(inputs);
      }
      listener.changed.notify_waiters();
      futures::future::ready(Ok(())).boxed()
    }))?;
    Ok(Self { stream, seen })
  }

  pub(crate) async fn finish(self) {
    self.stream.delivered().await;
    self.stream.stop().await;
  }

  /// # Errors
  pub(crate) async fn last_run(
    &self,
    opened: &HeadlessSession,
    cx: &Context,
  ) -> Result<(RunEnd, Option<String>), HeadlessWaitError> {
    self.stream.delivered().await;
    let last = self
      .seen
      .last_run
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .as_ref()
      .and_then(|inputs| inputs.last().copied());
    let Some(id) = last else {
      return Ok((RunEnd::NoRun, None));
    };
    let Some(handle) = opened.session.harness().submission(id, cx).await? else {
      return Ok((RunEnd::NoRun, None));
    };
    let state = handle.status(cx).await?.state;
    let detail = state
      .detail()
      .and_then(eukhe_chord::json::JsonValue::as_str)
      .filter(|detail| !detail.is_empty())
      .map(str::to_owned);
    Ok(match state.reason() {
      Some(reason) => (
        RunEnd::Unanswered(Unanswered::from_reason(reason)),
        detail.or_else(|| Some(reason.to_owned())),
      ),
      None if state.is_settled() => (RunEnd::Answered, None),
      None => (
        RunEnd::Unanswered(Unanswered::Other),
        Some(format!(
          "the run ended with its input still {:?}",
          state.status()
        )),
      ),
    })
  }
}

/// # Errors
pub(crate) async fn wait_quiescent(
  opened: &HeadlessSession,
  watch: &RunWatch,
  limit: Duration,
  cx: &Context,
) -> Result<Settled, HeadlessWaitError> {
  let gate = opened.session.budget();
  let budget = tokio::task::spawn_blocking(move || gate.report())
    .await
    .map_err(HeadlessWaitError::BudgetReport)?;
  let waited = tokio::time::Instant::now() + limit;
  let budget_deadline = budget
    .and_then(|report| report.deadline_ms)
    .map(deadline_instant);
  let (deadline, ends) = budget_deadline
    .filter(|until| *until < waited)
    .map_or((waited, Limit::Wait), |until| {
      (until, Limit::BudgetDeadline)
    });
  let conversation = opened.session.main();
  let deps = opened.session.deps();
  let harness = opened.session.harness();
  loop {
    let mut events = pin!(watch.seen.changed.notified());
    events.as_mut().enable();
    let mut wakes = pin!(opened.wakes.changed());
    wakes.as_mut().enable();
    tokio::select! {
        biased;
        idle = conversation.wait_for_idle(cx) => idle?,
        () = tokio::time::sleep_until(deadline) => {}
    }
    let (work, unknown) = pending_work(deps, harness, conversation.id(), cx)
      .await
      .map_or_else(
        |error| {
          tracing::warn!(%error, "print mode cannot read the session's pending work");
          (PendingWork::default(), true)
        },
        |work| (work, false),
      );
    let in_flight = opened.wakes.in_flight();
    let busy = conversation
      .wait_for_idle(cx)
      .now_or_never()
      .transpose()?
      .is_none();
    let limit_hit = tokio::time::Instant::now() >= deadline;
    let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    let decision = settle(&SettleFacts {
      busy,
      jobs: count(work.jobs.len() + usize::from(work.held_results)),
      kernel_jobs: count(work.kernel_jobs),
      children: count(work.children),
      workflow_runs: count(work.workflow_runs),
      wakes: count(in_flight),
      unknown,
      limit_hit,
    })?;
    match decision {
      Settle::Done => {
        let Some((reset, until_ms)) = park_reset(opened, deadline) else {
          return Ok(Settled::Quiescent);
        };
        eprintln!(
                    "eukhe: the provider's usage limit parked the session until {}; the run continues at the reset",
                    eukhe_daemon::util::iso_from_unix_ms(until_ms)
                );
        tokio::time::sleep_until(reset).await;
        if let Some(runtime) = deps.provider_runtime.get() {
          runtime.wake_park().await;
        }
      }
      Settle::GiveUp => {
        return Ok(Settled::GaveUp {
          work,
          limit: ends,
          busy,
          unknown,
        })
      }
      Settle::Wait if busy => {}
      Settle::Wait => {
        tokio::select! {
            () = events => {}
            () = wakes => {}
            () = kernel_background_jobs_settled(deps, conversation.id()), if work.kernel_jobs > 0 => {}
            () = tokio::time::sleep_until(deadline) => {}
        }
      }
    }
  }
}

fn park_reset(
  opened: &HeadlessSession,
  deadline: tokio::time::Instant,
) -> Option<(tokio::time::Instant, u64)> {
  let park = opened.session.deps().provider_runtime.get()?.quota_park()?;
  let reset = deadline_instant(park.resume_at_ms);
  (reset <= deadline).then_some((reset, park.resume_at_ms))
}

fn deadline_instant(until_ms: u64) -> tokio::time::Instant {
  let wait = until_ms.saturating_sub(eukhe_tui::budget_text::now_ms());
  tokio::time::Instant::now() + Duration::from_millis(wait)
}

pub(crate) fn still_running(work: &PendingWork, busy: bool, unknown: bool) -> String {
  let mut parts: Vec<String> = work
    .jobs
    .iter()
    .map(|job| format!("job {} ({})", job.id, job.label))
    .collect();
  let mut counted = |count: usize, one: &str, many: &str| {
    if count > 0 {
      parts.push(format!("{count} {}", if count == 1 { one } else { many }));
    }
  };
  counted(
    work.kernel_jobs,
    "kernel bash command",
    "kernel bash commands",
  );
  counted(work.children, "subagent", "subagents");
  counted(work.workflow_runs, "workflow run", "workflow runs");
  if busy {
    parts.push("main conversation".to_owned());
  }
  if unknown {
    parts.push("pending work the session could not read".to_owned());
  }
  if parts.is_empty() {
    "unsettled work".to_owned()
  } else {
    parts.join(", ")
  }
}
