use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::session::pending::pending_work;
use eukhe_durable::types::SubmissionId;
use tokio::sync::Notify;

use super::durable_host::bridge::inbox_previews;
use super::{lock_core, response_failure, response_success, DaemonResponse, SessionCore, Worker};
use crate::hosting::work_gate::{QuiesceAnswer, Work, WorkGate};
use crate::timeouts;

#[derive(Default)]
enum AdmissionState {
  #[default]
  None,
  Exclusive {
    submission: Option<SubmissionId>,
  },
  Shared {
    count: NonZeroU32,
  },
  Retained {
    submission: SubmissionId,
  },
}

impl AdmissionState {
  fn admit(self) -> Self {
    match self {
      Self::None | Self::Retained { .. } => Self::Exclusive { submission: None },
      Self::Exclusive { .. } => Self::Shared {
        count: NonZeroU32::MIN.saturating_add(1),
      },
      Self::Shared { count } => Self::Shared {
        count: count.saturating_add(1),
      },
    }
  }

  fn release(self) -> Self {
    match self {
      Self::None => Self::None,
      Self::Retained { submission } => Self::Retained { submission },
      Self::Exclusive { submission } => match submission {
        Some(submission) => Self::Retained { submission },
        None => Self::None,
      },
      Self::Shared { count } => match NonZeroU32::new(count.get().saturating_sub(1)) {
        Some(count) => Self::Shared { count },
        None => Self::None,
      },
    }
  }

  fn clear_submission(self) -> Self {
    match self {
      Self::Exclusive { .. } => Self::Shared {
        count: NonZeroU32::MIN,
      },
      Self::None | Self::Retained { .. } => Self::None,
      Self::Shared { count } => Self::Shared { count },
    }
  }

  fn record(self, submission: SubmissionId) -> Self {
    match self {
      Self::Exclusive { submission: None } => Self::Exclusive {
        submission: Some(submission),
      },
      state => state,
    }
  }

  fn admitted(&self) -> bool {
    matches!(self, Self::Exclusive { .. } | Self::Shared { .. })
  }

  fn submission(&self) -> Option<SubmissionId> {
    match self {
      Self::Exclusive { submission } => *submission,
      Self::Retained { submission } => Some(*submission),
      Self::None | Self::Shared { .. } => None,
    }
  }
}

#[derive(Default)]
pub(crate) struct RunGate {
  gate: WorkGate,
  epoch: u64,
  admission: AdmissionState,
  opened: Arc<Notify>,
}

impl RunGate {
  fn open(&mut self) {
    self.epoch += 1;
    self.gate.release();
    self.opened.notify_waiters();
  }

  pub(crate) fn admitted(&self) -> bool {
    self.admission.admitted()
  }

  pub(super) fn child_submission(&self) -> Option<SubmissionId> {
    self.admission.submission()
  }

  pub(crate) fn clear_child_submission(&mut self) {
    let current = std::mem::replace(&mut self.admission, AdmissionState::None);
    self.admission = current.clear_submission();
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Session is paused while the daemon decides a restart; retry")]
pub(crate) struct Quiesced;

pub(crate) struct RunAdmission {
  core: Arc<Mutex<SessionCore>>,
}

impl RunAdmission {
  pub(crate) async fn enter(core: &Arc<Mutex<SessionCore>>) -> Self {
    let opened = Arc::clone(&lock_core(core).run_gate.opened);
    loop {
      let notified = opened.notified();
      tokio::pin!(notified);
      notified.as_mut().enable();
      if let Ok(admission) = Self::try_enter(core) {
        return admission;
      }
      notified.await;
    }
  }

  /// # Errors
  pub(crate) fn try_enter(core: &Arc<Mutex<SessionCore>>) -> Result<Self, Quiesced> {
    let mut core_guard = lock_core(core);
    let run = &mut core_guard.run_gate;
    if run.gate.admits() {
      let current = std::mem::replace(&mut run.admission, AdmissionState::None);
      run.admission = current.admit();
      Ok(Self {
        core: Arc::clone(core),
      })
    } else {
      Err(Quiesced)
    }
  }

  pub(super) fn record_child_submission(&self, submission: SubmissionId) {
    let mut core = lock_core(&self.core);
    if core.runtime_kind == super::RuntimeKind::Subagent {
      let current = std::mem::replace(&mut core.run_gate.admission, AdmissionState::None);
      core.run_gate.admission = current.record(submission);
    }
  }
}

impl Drop for RunAdmission {
  fn drop(&mut self) {
    let mut locked = lock_core(&self.core);
    let current = std::mem::replace(&mut locked.run_gate.admission, AdmissionState::None);
    locked.run_gate.admission = current.release();
  }
}

impl Worker {
  pub(crate) async fn handle_quiesce(&self) -> DaemonResponse {
    const COMMAND: &str = "worker_quiesce";
    let busy = || response_failure(None, COMMAND, "Session has work in flight", None);
    let epoch = {
      let mut core = lock_core(&self.core);
      let work = core.shown_work();
      match core.run_gate.gate.quiesce(work) {
        QuiesceAnswer::Busy => return busy(),
        QuiesceAnswer::Quiesced => {
          core.run_gate.epoch += 1;
          core.run_gate.epoch
        }
      }
    };
    let durable_idle = background_work(&self.session, &self.user_bash).await == Work::Idle;
    let mut core = lock_core(&self.core);
    if core.run_gate.epoch != epoch {
      return busy();
    }
    let work = if durable_idle {
      core.work()
    } else {
      Work::Ongoing
    };
    match work {
      Work::Idle => {
        let held = Arc::clone(&self.core);
        tokio::spawn(async move {
          tokio::time::sleep(Duration::from_millis(timeouts::derived().quiesce_hold_ms)).await;
          let mut core = lock_core(&held);
          if core.run_gate.epoch == epoch {
            core.run_gate.open();
          }
        });
        response_success(None, COMMAND, None)
      }
      Work::Ongoing => {
        core.run_gate.open();
        busy()
      }
    }
  }

  pub(crate) fn handle_release(&self) -> DaemonResponse {
    lock_core(&self.core).run_gate.open();
    response_success(None, "worker_release", None)
  }

  pub(crate) async fn session_work(&self) -> Work {
    let shown = lock_core(&self.core).shown_work();
    match shown {
      Work::Ongoing => Work::Ongoing,
      Work::Idle => background_work(&self.session, &self.user_bash).await,
    }
  }
}

pub(crate) async fn background_work(
  session: &super::durable_host::SessionSlot,
  user_bash: &crate::hosting::user_bash::UserBash,
) -> Work {
  if user_bash.is_running() {
    return Work::Ongoing;
  }
  let Some(hosted) = session.get() else {
    return Work::Idle;
  };
  let Ok(main) = hosted.main() else {
    return Work::Idle;
  };
  let cx = &BACKGROUND_CONTEXT;
  let pending = pending_work(hosted.deps(), hosted.harness(), main.id(), cx).await;
  let inbox = inbox_previews(hosted.harness(), main.id(), cx).await;
  let idle =
    pending.is_ok_and(|pending| pending.is_none()) && inbox.is_ok_and(|inbox| inbox.is_empty());
  if idle {
    Work::Idle
  } else {
    Work::Ongoing
  }
}

#[cfg(test)]
#[path = "run_gate_tests.rs"]
mod tests;
