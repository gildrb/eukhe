use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use eukhe_types::daemon::agent_roster::summary_work;
use serde_json::json;
use tokio::sync::Notify;

use super::{ResidentWorker, RouteAdmission, Supervisor};
use crate::hosting::work_gate::{idle_shutdown_commits, QuiesceAnswer};
use crate::timeouts::QUIESCE_ANSWER_MS;

#[derive(Default)]
pub(crate) struct ReplacementGate {
  deciding: AtomicBool,
  launches: AtomicUsize,
  opened: Notify,
}

impl ReplacementGate {
  pub(crate) async fn enter_launch(&self) -> LaunchTicket<'_> {
    loop {
      let opened = self.opened.notified();
      tokio::pin!(opened);
      opened.as_mut().enable();
      self.launches.fetch_add(1, Ordering::SeqCst);
      if !self.deciding.load(Ordering::SeqCst) {
        return LaunchTicket { gate: self };
      }
      self.launches.fetch_sub(1, Ordering::SeqCst);
      opened.await;
    }
  }

  pub(crate) fn open(&self) {
    self.deciding.store(false, Ordering::SeqCst);
    self.opened.notify_waiters();
  }
}

pub(crate) struct LaunchTicket<'a> {
  gate: &'a ReplacementGate,
}

impl Drop for LaunchTicket<'_> {
  fn drop(&mut self) {
    self.gate.launches.fetch_sub(1, Ordering::SeqCst);
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdleShutdown {
  Commit,
  Busy,
}

impl Supervisor {
  pub(super) async fn decide_idle_shutdown(self: &Arc<Self>) -> IdleShutdown {
    let gate = &self.replacement_gate;
    if gate.deciding.swap(true, Ordering::SeqCst) {
      return IdleShutdown::Busy;
    }
    if gate.launches.load(Ordering::SeqCst) > 0 {
      gate.open();
      return IdleShutdown::Busy;
    }
    let residents = self.registry.list().await;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(QUIESCE_ANSWER_MS);
    let answers = futures::future::join_all(residents.iter().map(|resident| async move {
      let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
      match self
        .route_command_typed(
          resident,
          "worker_quiesce",
          json!({}),
          u64::try_from(remaining.as_millis()).unwrap_or(QUIESCE_ANSWER_MS),
          RouteAdmission::Control,
        )
        .await
      {
        Ok(response) if response.success => QuiesceAnswer::Quiesced,
        Ok(_) => QuiesceAnswer::Busy,
        Err(error) => self.unanswered_quiesce(resident, &error),
      }
    }))
    .await;
    if idle_shutdown_commits(&answers) {
      return IdleShutdown::Commit;
    }
    futures::future::join_all(residents.iter().map(|resident| async move {
      if let Err(error) = self
        .route_command_typed(
          resident,
          "worker_release",
          json!({}),
          QUIESCE_ANSWER_MS,
          RouteAdmission::Control,
        )
        .await
      {
        self.log_line(&format!(
          "session worker {} release failed: {error:#}",
          resident.worker_id
        ));
      }
    }))
    .await;
    gate.open();
    IdleShutdown::Busy
  }

  fn unanswered_quiesce(&self, resident: &ResidentWorker, error: &anyhow::Error) -> QuiesceAnswer {
    let recorded = self
      .roster
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .entries_for_worker(&resident.worker_id)
      .into_iter()
      .find_map(|entry| summary_work(&entry.summary));
    if let Some(work) = recorded {
      self.log_line(&format!(
                "session worker {} did not answer the idle check ({error:#}); it last reported {work}: busy",
                resident.worker_id
            ));
      QuiesceAnswer::Busy
    } else {
      self.log_line(&format!(
                "session worker {} did not answer the idle check ({error:#}) and has no work recorded: it holds no work",
                resident.worker_id
            ));
      QuiesceAnswer::Quiesced
    }
  }
}

#[cfg(test)]
#[path = "idle_shutdown_tests.rs"]
mod tests;
