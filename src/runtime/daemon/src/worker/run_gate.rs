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
enum ChildSubmission {
  #[default]
  None,
  Exclusive,
  Admitted(SubmissionId),
}

#[derive(Default)]
pub(crate) struct RunGate {
  gate: WorkGate,
  epoch: u64,
  admissions: u32,
  child: ChildSubmission,
  opened: Arc<Notify>,
}

impl RunGate {
  fn open(&mut self) {
    self.epoch += 1;
    self.gate.release();
    self.opened.notify_waiters();
  }

  pub(crate) fn admitted(&self) -> bool {
    self.admissions > 0
  }

  pub(super) fn child_submission(&self) -> Option<SubmissionId> {
    match self.child {
      ChildSubmission::Admitted(id) => Some(id),
      ChildSubmission::None | ChildSubmission::Exclusive => None,
    }
  }

  pub(crate) fn clear_child_submission(&mut self) {
    self.child = ChildSubmission::None;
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
      run.child = if run.admitted() {
        ChildSubmission::None
      } else {
        ChildSubmission::Exclusive
      };
      run.admissions += 1;
      Ok(Self {
        core: Arc::clone(core),
      })
    } else {
      Err(Quiesced)
    }
  }

  pub(super) fn record_child_submission(&self, submission: SubmissionId) {
    let mut core = lock_core(&self.core);
    if core.runtime_kind == super::RuntimeKind::Subagent
      && matches!(core.run_gate.child, ChildSubmission::Exclusive)
    {
      core.run_gate.child = ChildSubmission::Admitted(submission);
    }
  }
}

impl Drop for RunAdmission {
  fn drop(&mut self) {
    let mut locked = lock_core(&self.core);
    locked.run_gate.admissions = locked.run_gate.admissions.saturating_sub(1);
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
