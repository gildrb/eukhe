use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use eukhe_types::daemon::agent_roster::summary_work;
use serde_json::json;
use tokio::sync::Notify;

use super::{ResidentWorker, RouteAdmission, Supervisor};
use crate::timeouts::QUIESCE_ANSWER_MS;
use crate::work_gate::{idle_shutdown_commits, QuiesceAnswer};

/// The gate an idle shutdown holds while it decides.
#[derive(Default)]
pub(crate) struct ReplacementGate {
  /// An idle shutdown is deciding.
  deciding: AtomicBool,
  /// Worker launches in flight (each holds a [`LaunchTicket`]).
  launches: AtomicUsize,
  /// Wakes the launches that wait for the decision.
  opened: Notify,
}

impl ReplacementGate {
  /// Enter one worker launch (a create, a relaunch, an adoption); wait
  /// while an idle shutdown decides. After the wait the caller checks
  /// whether the supervisor is shutting down.
  pub(crate) async fn enter_launch(&self) -> LaunchTicket<'_> {
    loop {
      // Register for the wake before the gate is read, so an open
      // between the read and the wait is not missed.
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

  /// End the decision: the launches that waited go on.
  pub(crate) fn open(&self) {
    self.deciding.store(false, Ordering::SeqCst);
    self.opened.notify_waiters();
  }
}

/// One worker launch in flight; an idle shutdown that starts meanwhile is
/// busy.
pub(crate) struct LaunchTicket<'a> {
  gate: &'a ReplacementGate,
}

impl Drop for LaunchTicket<'_> {
  fn drop(&mut self) {
    self.gate.launches.fetch_sub(1, Ordering::SeqCst);
  }
}

/// The idle shutdown's decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IdleShutdown {
  /// Every worker quiesced. The replacement gate stays closed: the
  /// caller sets the shutdown gate and then opens it.
  Commit,
  /// Some session has work: the workers were released and the gate is
  /// open again.
  Busy,
}

impl Supervisor {
  /// Phases 1 and 2 of the idle shutdown, and phase 3 when it does not
  /// commit (see the module docs).
  pub(super) async fn decide_idle_shutdown(self: &Arc<Self>) -> IdleShutdown {
    let gate = &self.replacement_gate;
    if gate.deciding.swap(true, Ordering::SeqCst) {
      // Another idle shutdown decides: this one does not wait for it.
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
        // The worker's own hold opens its gate when the release
        // does not reach it.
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

  /// The answer of a worker that left its quiesce unanswered: busy only
  /// with work recorded in the supervisor's roster (the rows the worker
  /// last pushed).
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
