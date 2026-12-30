use std::sync::{Arc, Weak};
use std::time::Duration;

use eukhe_types::daemon::DaemonWorkerCommand;

use super::interrupted_runs::InterruptedRun;
use super::{ResidentWorker, RouteAdmission, Supervisor};
use crate::timeouts::{WORKER_PROBE_INTERVAL_MS, WORKER_UNRESPONSIVE_MS};

const KILL_RETRY_ATTEMPTS: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ping {
  Answered,
  Unanswered,
  Disconnected,
}

impl Supervisor {
  pub(super) fn spawn_responsiveness_probe(
    self: &Arc<Self>,
    resident: &Arc<ResidentWorker>,
    epoch: u64,
  ) {
    let supervisor = Arc::clone(self);
    let resident = Arc::downgrade(resident);
    tokio::spawn(async move { supervisor.probe_responsiveness(resident, epoch).await });
  }

  #[tracing::instrument(skip(self, resident))]
  async fn probe_responsiveness(self: Arc<Self>, resident: Weak<ResidentWorker>, epoch: u64) {
    'probe: loop {
      tokio::time::sleep(Duration::from_millis(WORKER_PROBE_INTERVAL_MS)).await;
      let Some(resident) = resident.upgrade() else {
        return;
      };
      for wait_ms in [WORKER_UNRESPONSIVE_MS, WORKER_PROBE_INTERVAL_MS] {
        if !self.probes(&resident, epoch) {
          return;
        }
        match self.ping(&resident, wait_ms).await {
          Ping::Answered => continue 'probe,
          Ping::Disconnected => return,
          Ping::Unanswered => {}
        }
      }
      if !self.probes(&resident, epoch) {
        return;
      }
      self.kill_unresponsive_worker(&resident, epoch).await;
    }
  }

  fn probes(&self, resident: &Arc<ResidentWorker>, epoch: u64) -> bool {
    resident.connection_is_current(epoch)
      && !self.is_stopping(resident)
      && !resident.route_state().is_retired()
  }

  async fn ping(&self, resident: &Arc<ResidentWorker>, wait_ms: u64) -> Ping {
    let Ok(payload) = serde_json::to_value(DaemonWorkerCommand::WorkerPing {
      id: None,
      rest: serde_json::Map::default(),
    }) else {
      return Ping::Disconnected;
    };
    let route = self.route_command(
      resident,
      "worker_ping",
      payload,
      wait_ms.saturating_add(WORKER_PROBE_INTERVAL_MS),
      RouteAdmission::Control,
    );
    match tokio::time::timeout(Duration::from_millis(wait_ms), route).await {
      Ok(Ok(_)) => Ping::Answered,
      Ok(Err(_)) => Ping::Disconnected,
      Err(_elapsed) => Ping::Unanswered,
    }
  }

  async fn kill_unresponsive_worker(self: &Arc<Self>, resident: &Arc<ResidentWorker>, epoch: u64) {
    let (pid, start_id, session_file) = {
      let descriptor = resident.descriptor.lock().await;
      (
        u32::try_from(descriptor.pid).unwrap_or(0),
        descriptor.process_start_id.clone(),
        descriptor.session_file.clone(),
      )
    };
    if pid == 0 || pid == std::process::id() {
      return;
    }
    self.log_line(&format!(
      "session worker {} (pid {pid}) did not answer for {}s; killing it to restart it",
      resident.worker_id,
      WORKER_UNRESPONSIVE_MS / 1_000
    ));
    if let Some(session_file) = &session_file {
      self.interrupted_runs.declare(
        session_file,
        InterruptedRun::Unresponsive {
          after_ms: WORKER_UNRESPONSIVE_MS,
        },
      );
    }
    for attempt in 1..=KILL_RETRY_ATTEMPTS {
      match crate::supervisor::boot_reap::stop_process(pid, start_id.clone()).await {
        crate::supervisor::boot_reap::ReapOutcome::Survived => {
          if attempt == KILL_RETRY_ATTEMPTS {
            self.log_line(&format!(
                            "session worker {} (pid {pid}) survived {KILL_RETRY_ATTEMPTS} kill attempts; leaving it to the connection exit path",
                            resident.worker_id
                        ));
            return;
          }
          if attempt == 1 {
            self.log_line(&format!(
                            "session worker {} (pid {pid}) survived its kill; retrying while the connection stays live",
                            resident.worker_id
                        ));
          }
        }
        crate::supervisor::boot_reap::ReapOutcome::AlreadyGone
        | crate::supervisor::boot_reap::ReapOutcome::Term
        | crate::supervisor::boot_reap::ReapOutcome::Kill => return,
      }
      tokio::time::sleep(Duration::from_millis(WORKER_PROBE_INTERVAL_MS)).await;
      if !self.probes(resident, epoch) {
        return;
      }
    }
  }
}
