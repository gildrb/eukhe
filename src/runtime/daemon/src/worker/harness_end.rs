use std::sync::{Arc, Weak};

use anyhow::Context;
use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_durable::session::SessionEnd;

use super::{lock_core, HostedSession, Worker};
use crate::journal::WorkerFailure;

const FAILURE_RECORD_ATTEMPTS: usize = 3;

pub(crate) const HARNESS_FAILED_EXIT_CODE: i32 = 75;

#[derive(Clone)]
pub(super) struct HarnessFailureHandoff {
  failure: WorkerFailure,
  session: Weak<HostedSession>,
}

impl Worker {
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

  /// # Errors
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
            let _side_questions = self.side_questions.suspend();
            if let Some(hosted) = self.session.take_if(&expected) {
              if let Err(error) = hosted.close(&BACKGROUND_CONTEXT).await {
                eprintln!("eukhe-daemon worker: closing the failed session: {error}");
              }
              return Ok(failure);
            }
          }
        }
      }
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
