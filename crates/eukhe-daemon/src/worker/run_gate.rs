use std::sync::{Arc, Mutex};
use std::time::Duration;

use eukhe_chord::context::BACKGROUND_CONTEXT;
use eukhe_core::durable::pending::pending_work;
use tokio::sync::Notify;

use super::durable_host::bridge::inbox_previews;
use super::{lock_core, response_failure, response_success, DaemonResponse, SessionCore, Worker};
use crate::timeouts;
use crate::work_gate::{QuiesceAnswer, Work, WorkGate};

#[derive(Default)]
pub(crate) struct RunGate {
  gate: WorkGate,
  epoch: u64,
  admissions: u32,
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
    let mut locked = lock_core(core);
    if locked.run_gate.gate.admits() {
      locked.run_gate.admissions += 1;
      Ok(Self {
        core: Arc::clone(core),
      })
    } else {
      Err(Quiesced)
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
  user_bash: &crate::user_bash::UserBash,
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
mod tests {
  use std::sync::{Arc, Mutex};

  use serde_json::json;

  use super::{lock_core, Quiesced, RunAdmission};
  use crate::journal::WorkerRecoveryJournal;
  use crate::protocol::{response_failure, response_success};
  use crate::work_gate::{QuiesceAnswer, Work};
  use crate::worker::{SessionCore, Worker, WorkerConfig};

  #[tokio::test]
  async fn a_run_start_waits_at_a_quiesced_gate_until_it_opens() {
    let core = Arc::new(Mutex::new(SessionCore::test_core("/".to_string())));
    assert_eq!(
      lock_core(&core).run_gate.gate.quiesce(Work::Idle),
      QuiesceAnswer::Quiesced
    );
    assert_eq!(RunAdmission::try_enter(&core).err(), Some(Quiesced));
    let waiting = RunAdmission::enter(&core);
    tokio::pin!(waiting);
    assert!(futures::poll!(&mut waiting).is_pending());
    lock_core(&core).run_gate.open();
    let admission = waiting.await;
    assert_eq!(lock_core(&core).run_gate.admissions, 1);
    drop(admission);
    assert_eq!(lock_core(&core).run_gate.admissions, 0);
  }

  fn uncreated_worker(dir: &std::path::Path) -> Worker {
    std::fs::create_dir_all(dir.join("agent")).expect("agent dir");
    std::fs::create_dir_all(dir.join("work")).expect("cwd");
    let worker = Worker::new(
      WorkerConfig {
        socket_path: dir.join("worker.sock"),
        supervisor_socket_path: std::path::PathBuf::new(),
        token: "token".to_owned(),
        worker_instance_id: String::new(),
        active_session_id: "worker-test".to_owned(),
        agent_dir: dir.join("agent"),
        recovery_journal_path: dir.join("recovery.jsonl"),
        script: Some(json!({ "responses": [] })),
      },
      None,
    );
    *worker.recovery.lock().unwrap() =
      Some(WorkerRecoveryJournal::open(&dir.join("recovery.jsonl")).expect("journal"));
    worker
  }

  async fn created_worker(dir: &std::path::Path) -> Arc<Worker> {
    let worker = uncreated_worker(dir);
    let created = worker
      .dispatch(
        "create",
        &json!({ "noSession": true, "cwd": dir.join("work") }),
      )
      .await;
    assert!(created.success, "create failed: {created:?}");
    Arc::new(worker)
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn a_worker_still_initializing_quiesces() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = uncreated_worker(dir.path());
    assert_eq!(
      worker.dispatch("worker_quiesce", &json!({})).await,
      response_success(None, "worker_quiesce", None)
    );
    assert_eq!(RunAdmission::try_enter(&worker.core).err(), Some(Quiesced));
  }

  #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
  async fn a_quiesce_is_busy_while_a_run_start_is_admitted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let worker = created_worker(dir.path()).await;
    let admitted = RunAdmission::try_enter(&worker.core).expect("an open gate");
    assert_eq!(
      worker.dispatch("worker_quiesce", &json!({})).await,
      response_failure(None, "worker_quiesce", "Session has work in flight", None)
    );
    drop(admitted);
    assert_eq!(
      worker.dispatch("worker_quiesce", &json!({})).await,
      response_success(None, "worker_quiesce", None)
    );
    assert_eq!(RunAdmission::try_enter(&worker.core).err(), Some(Quiesced));
    assert_eq!(
      worker.dispatch("worker_release", &json!({})).await,
      response_success(None, "worker_release", None)
    );
    assert!(RunAdmission::try_enter(&worker.core).is_ok());
  }
}
