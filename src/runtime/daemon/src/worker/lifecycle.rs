use super::session_core::RuntimeKind;
use anyhow::Context as _;
use eukhe_bend::rules::headless::{settle, Settle, SettleFacts};
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::execution::rlm::kernel_background_jobs_settled;
use eukhe_core::orchestration::children::unsettled_child_tasks;
use eukhe_core::orchestration::workflow::unsettled_run_tasks;
use eukhe_core::session::pending::{pending_work, PendingWorkError};
use eukhe_durable::session::SessionError;
use futures::FutureExt;
use serde_json::Value;

use super::{lock_core, CommandResult, Worker};

pub(super) async fn replace_forwarder(
  slot: &std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
  task: Option<tokio::task::JoinHandle<()>>,
) {
  let previous = {
    std::mem::replace(
      &mut *slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner),
      task,
    )
  };
  if let Some(previous) = previous {
    previous.abort();
    match previous.await {
      Ok(()) => {}
      Err(error) if error.is_cancelled() => {}
      Err(error) => eprintln!("eukhe-daemon worker: session forwarder failed: {error}"),
    }
  }
}

#[derive(Debug, thiserror::Error)]
enum IdleWaitError {
  #[error("Session is still initializing")]
  Initializing,
  #[error("The session was replaced while waiting for it to finish")]
  Replaced,
  #[error(transparent)]
  Session(#[from] SessionError),
  #[error(transparent)]
  Pending(#[from] PendingWorkError),
  #[error(transparent)]
  Settle(#[from] eukhe_bend::Error),
}

impl Worker {
  pub(crate) async fn handle_shutdown(&self) -> CommandResult {
    lock_core(&self.core).shutdown_requested = true;
    self
      .side_questions
      .abort_all_and_settle(super::SIDE_QUESTION_SETTLE_TIMEOUT)
      .await;
    self.user_bash.abort();
    let hosted = self.session.get();
    let _watches = if let Some(hosted) = &hosted {
      hosted
        .close_rlm_children(crate::rlm_children::ChildCloseReason::Shutdown)
        .await
        .inspect_err(|_| lock_core(&self.core).shutdown_requested = false)
        .context("close RLM children")?
    } else {
      None
    };
    if let Err(error) = self.record_recovery(false, "shutdown") {
      lock_core(&self.core).shutdown_requested = false;
      return Err(error).context("record shutdown recovery");
    }
    self.close_hosted_session().await;
    let reporter = self
      .herdr
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .clone();
    reporter.release().await;
    Ok(None)
  }

  pub(crate) async fn handle_handover(&self) -> CommandResult {
    lock_core(&self.core).shutdown_requested = true;
    if let Err(error) = crate::hosting::supervisor_lost::hand_over(
      self,
      crate::hosting::supervisor_lost::HandoverCause::Replaced,
    )
    .await
    {
      lock_core(&self.core).shutdown_requested = false;
      return Err(error).context("record handover recovery");
    }
    Ok(None)
  }

  /// # Errors
  pub(crate) async fn bind_scheduled_jobs(&self) -> anyhow::Result<()> {
    let binding = {
      let core = lock_core(&self.core);
      crate::scheduling::scheduled_jobs::live_binding(&core)
    };
    if let Some((binding, artifact_dir)) = binding {
      self.scheduled.bind_session(binding, artifact_dir).await?;
    }
    Ok(())
  }

  async fn wait_until_idle(
    &self,
    payload: &Value,
  ) -> Result<std::sync::Arc<super::HostedSession>, IdleWaitError> {
    let cx = &BACKGROUND_CONTEXT;
    let flag = |name: &str| payload.get(name).and_then(Value::as_bool).unwrap_or(false);
    let rlm_quiescence = flag("waitForRlmQuiescence");
    let background_jobs = flag("waitForBackgroundJobs");
    let Some(hosted) = self.session.get() else {
      return Err(::core::convert::Into::into(IdleWaitError::Initializing));
    };
    let main = hosted.main()?;
    let notices = &hosted.binding.wakes;
    loop {
      main.wait_for_idle(cx).await?;
      if !rlm_quiescence {
        break;
      }
      let mut unsettled = unsettled_child_tasks(hosted.harness(), main.id(), cx).await?;
      unsettled.extend(unsettled_run_tasks(hosted.harness(), main.id(), cx).await?);
      if !unsettled.is_empty() {
        for task in unsettled {
          hosted.harness().wait_for_task(task, cx).await?;
        }
        continue;
      }
      if !background_jobs {
        break;
      }
      let mut pulse = hosted.deps().jobs.pulse();
      let pending = pending_work(hosted.deps(), hosted.harness(), main.id(), cx).await?;
      let changed = notices.changed();
      tokio::pin!(changed);
      changed.as_mut().enable();
      let wakes = notices.in_flight();
      let busy = main.wait_for_idle(cx).now_or_never().transpose()?.is_none();
      let count = |count: usize| u64::try_from(count).unwrap_or(u64::MAX);
      let facts = SettleFacts {
        busy,
        jobs: count(pending.jobs.len() + usize::from(pending.held_results)),
        kernel_jobs: count(pending.kernel_jobs),
        children: count(pending.children),
        workflow_runs: count(pending.workflow_runs),
        wakes: count(wakes),
        unknown: false,
        limit_hit: false,
      };
      match settle(&facts)? {
        Settle::Done | Settle::GiveUp => break,
        Settle::Wait => {}
      }
      if let Some(first) = pending.jobs.first() {
        if let Some(job) = hosted.deps().jobs.get(first.id.as_str()) {
          job.ended().await;
        }
      } else if pending.kernel_jobs > 0 {
        kernel_background_jobs_settled(hosted.deps(), main.id()).await;
      } else if wakes > 0 {
        changed.await;
      } else if pending.held_results {
        let _ = pulse.changed().await;
      }
    }
    hosted.events_delivered().await;
    hosted.binding.current().ok_or(IdleWaitError::Replaced)
  }

  pub(crate) async fn handle_wait_for_idle(&self, payload: &Value) -> CommandResult {
    let expected = payload
      .get(crate::rlm_children::RLM_CONFIRM)
      .and_then(Value::as_str)
      .filter(|_| {
        payload["waitForRlmQuiescence"] == true && payload["waitForBackgroundJobs"] == true
      })
      .and_then(|session| {
        let core = lock_core(&self.core);
        if core.session_id == session {
          core.run_gate.child_submission()
        } else {
          None
        }
      });
    let hosted = self.wait_until_idle(payload).await?;
    let confirmed = expected.and_then(|id| self.confirmed_child(&hosted, id));
    Ok(confirmed.map(serde_json::to_value).transpose()?)
  }

  pub(crate) async fn handle_wait_for_headless_completion(&self, payload: &Value) -> CommandResult {
    self.ready()?;
    let hosted = self.wait_until_idle(payload).await?;
    let main = hosted.main()?;
    let cx = &BACKGROUND_CONTEXT;
    let state =
      eukhe_core::orchestration::autonomous::autonomous_state(hosted.harness(), main.id(), cx)
        .await?;
    let budget =
      eukhe_core::orchestration::autonomous::budget_report(&hosted.deps().budget).await?;
    Ok(Some(
      serde_json::to_value(state.status(budget)).unwrap_or(Value::Null),
    ))
  }
}

pub(super) fn active_lifecycle(
  runtime_kind: RuntimeKind,
  messageless: bool,
  busy: bool,
) -> &'static str {
  if runtime_kind == RuntimeKind::Subagent || !messageless || busy {
    "live"
  } else {
    "draft"
  }
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use eukhe_core::orchestration::jobs::{JobEvent, JobKind, JobResult, JobSpec};
  use eukhe_types::job::{CellStatus, JobId};
  use serde_json::json;

  #[tokio::test]
  async fn background_idle_waits_for_a_held_result_to_be_taken() -> anyhow::Result<()> {
    let (_dir, worker) = crate::durable_test_support::created_worker("alpha", json!([])).await;
    let hosted = worker.ready_session()?;
    let jobs = &hosted.deps().jobs;
    let start = jobs
      .record_start(JobId::new("cell-1")?, JobKind::Cell, "cell".to_owned())
      .await?;
    let job = jobs.start(
      start,
      JobSpec {
        truncation: eukhe_durable::harness::Truncation::default(),
        written: 0,
        kill: Box::new(|_| {}),
      },
    );
    job.watch();
    job.record(JobEvent::Exited(0));
    job.settle(
      JobResult {
        status: CellStatus::Ok,
        output: "done".to_owned(),
      },
      None,
    );
    assert!(!job.is_running() && jobs.pending_work());
    let mut payload = json!({"waitForRlmQuiescence": true});
    worker.handle_wait_for_idle(&payload).await?;
    payload["waitForBackgroundJobs"] = json!(true);
    let wait = worker.handle_wait_for_idle(&payload);
    tokio::pin!(wait);
    tokio::time::pause();
    assert!(tokio::time::timeout(Duration::from_secs(1), &mut wait)
      .await
      .is_err());
    tokio::time::resume();
    assert!(job.take().is_some());
    tokio::time::timeout(Duration::from_secs(5), wait).await??;
    Ok(())
  }
}
