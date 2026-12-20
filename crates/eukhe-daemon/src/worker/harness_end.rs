//! The worker's end when its durable Harness fails. A failed Harness (a
//! Storage error closes its Session) runs nothing more, so the worker
//! cannot serve the session any longer: it records the typed failure in
//! the recovery journal, closes the session, and exits non-zero. The
//! supervisor's restart path then revives the session from Storage, where
//! its run and its queued inputs survive (ADR 0004: lifecycle derives from
//! durable state, so the reopened Harness resumes what it holds).

use std::sync::{Arc, Weak};

use anyhow::Context;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::session::SessionEnd;

use super::{lock_core, HostedSession, Worker};
use crate::journal::WorkerFailure;

/// Bounded retries for the failure evidence before the session is closed.
const FAILURE_RECORD_ATTEMPTS: usize = 3;

/// The worker's exit status after its Harness failed (`EX_TEMPFAIL`: the
/// session is retried by its revival).
pub(crate) const HARNESS_FAILED_EXIT_CODE: i32 = 75;

/// A failed Harness and the session identity that produced it.
#[derive(Clone)]
pub(super) struct HarnessFailureHandoff {
  failure: WorkerFailure,
  session: Weak<HostedSession>,
}

impl Worker {
  /// Watch `hosted`'s Harness end: a failure of the session this worker
  /// still hosts arms [`Worker::retire_failed_harness`]. A session the
  /// worker closed (shutdown, kill) or replaced ended on purpose.
  pub(crate) fn watch_harness_end(&self, hosted: &Arc<HostedSession>) {
    let ended = hosted.harness().closed();
    let slot = self.session.clone();
    let failure = self.harness_failure.clone();
    let watched = Arc::downgrade(hosted);
    tokio::spawn(async move {
      match ended.await {
        SessionEnd::Closed => {}
        SessionEnd::Failed { error } => {
          let hosted_still = watched.upgrade().is_some_and(|watched| {
            slot
              .get()
              .is_some_and(|current| Arc::ptr_eq(&current, &watched))
              && watched.session().is_ok()
          });
          if hosted_still {
            failure.send_replace(Some(HarnessFailureHandoff {
              failure: WorkerFailure::HarnessFailed {
                error: error.to_string(),
              },
              session: watched,
            }));
          }
        }
      }
    });
  }

  /// Retire the failed Harness only after the failure evidence is durable.
  ///
  /// # Errors
  ///
  /// The recovery journal could not persist the typed failure; the
  /// session and listener stay open so the caller refuses the exit.
  pub(crate) async fn try_retire_failed_harness(&self) -> anyhow::Result<WorkerFailure> {
    let mut failed = self.harness_failure.subscribe();
    loop {
      if let Some(handoff) = failed.borrow_and_update().clone() {
        let HarnessFailureHandoff { failure, session } = handoff;
        if let Some(expected) = session.upgrade() {
          let _replacement_gate = self.replacement_gate.lock().await;
          if self
            .session
            .get()
            .is_some_and(|current| Arc::ptr_eq(&current, &expected))
          {
            let mut last_error = None;
            for _ in 0..FAILURE_RECORD_ATTEMPTS {
              match self.record_worker_failure(&failure) {
                Ok(()) => {
                  last_error = None;
                  break;
                }
                Err(error) => last_error = Some(error),
              }
            }
            if let Some(error) = last_error {
              return Err(error);
            }
            if let Some(hosted) = self.session.take_if(&expected) {
              if let Err(error) = hosted.close(&BACKGROUND_CONTEXT).await {
                eprintln!("eukhe-daemon worker: closing the failed session: {error}");
              }
              return Ok(failure);
            }
          }
        }
      }
      // A stale handoff must not retire a replacement; wait for a newer one.
      if failed.changed().await.is_err() {
        std::future::pending::<()>().await;
      }
    }
  }

  fn record_worker_failure(&self, failure: &WorkerFailure) -> anyhow::Result<()> {
    let (active_session_id, session_id, session_file) = {
      let core = lock_core(&self.core);
      (
        core.active_session_id.clone(),
        core.session_id.clone(),
        core.session_file(),
      )
    };
    if let Some(journal) = self
      .recovery
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .as_mut()
    {
      journal
        .record_failure(
          &active_session_id,
          &session_id,
          session_file.as_deref(),
          failure.clone(),
        )
        .context("record harness failure evidence")?;
    }
    Ok(())
  }
}
