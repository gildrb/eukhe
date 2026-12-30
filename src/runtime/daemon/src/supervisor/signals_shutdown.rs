use std::time::Duration;

use super::{json, Arc, ClientRouting, Ordering, Supervisor, Value};

const SHUTDOWN_RESPONSE_GRACE: Duration = Duration::from_secs(1);
const STOP_TOMBSTONE_ATTEMPTS: u32 = 3;
const STOP_TOMBSTONE_RETRY_DELAY: Duration = Duration::from_millis(100);
const SHUTDOWN_RETRY_DELAY: Duration = Duration::from_secs(1);

pub(super) fn daemon_closing_shutdown_event() -> Value {
  json!({ "type": "daemon_closing", "reason": "shutdown" })
}

impl Supervisor {
  pub(super) async fn ensure_shutdown_started(self: &Arc<Self>) {
    if self.shutdown_started.swap(true, Ordering::SeqCst) {
      return;
    }
    self.begin_shutdown().await;
  }

  pub(super) fn schedule_shutdown_start(self: &Arc<Self>, connection_id: String) {
    let supervisor = Arc::clone(self);
    tokio::spawn(async move {
      tokio::time::sleep(SHUTDOWN_RESPONSE_GRACE).await;
      let owns =
        supervisor.shutdown_owner.lock().unwrap().as_deref() == Some(connection_id.as_str());
      if owns {
        supervisor.ensure_shutdown_started().await;
      }
    });
  }

  pub(super) async fn begin_shutdown(self: &Arc<Self>) {
    self.shutting_down.store(true, Ordering::SeqCst);
    let mut pending = self.registry.list().await;
    loop {
      let results = futures::future::join_all(pending.into_iter().map(|resident| async move {
                let mut persisted = false;
                for attempt in 1..=STOP_TOMBSTONE_ATTEMPTS {
                    match self.persist_stop_tombstone(&resident, crate::supervisor::stop_cleanup::StopIntent::Archive).await {
                        Ok(()) => {
                            persisted = true;
                            break;
                        }
                        Err(error) => {
                            self.log_line(&format!(
                                "session worker {} stop tombstone persist failed (attempt {attempt}/{STOP_TOMBSTONE_ATTEMPTS}): {error:#}",
                                resident.worker_id
                            ));
                            if attempt < STOP_TOMBSTONE_ATTEMPTS {
                                tokio::time::sleep(STOP_TOMBSTONE_RETRY_DELAY).await;
                            }
                        }
                    }
                }
                if !persisted {
                    self.log_line(&format!(
                        "session worker {} left untouched: shutdown incomplete because its stop tombstone could not persist",
                        resident.worker_id
                    ));
                    return (resident, false);
                }
                resident.note_retired();
                self.shut_down_within_grace(&resident).await;
                (resident, true)
            }))
            .await;
      let mut failed = Vec::new();
      for (resident, complete) in results {
        if !complete {
          failed.push(resident);
        }
      }
      if failed.is_empty() {
        break;
      }
      self.log_line(&format!(
        "shutdown incomplete: {} worker(s) could not persist their stop tombstone; retrying",
        failed.len()
      ));
      tokio::time::sleep(SHUTDOWN_RETRY_DELAY).await;
      pending = failed;
    }
    self.registry.clear().await;
    self.accept_exit.store(true, Ordering::SeqCst);
    self.shutdown_notify.notify_one();
  }

  pub(crate) fn begin_signal_drain(self: &Arc<Self>) -> bool {
    if self.shutting_down.swap(true, Ordering::SeqCst) {
      return false;
    }
    self.log_line(
            "received shutdown signal; entering graceful drain: new client commands refused, running turns settle through the workers' routed shutdown",
        );
    let _ = self.events.send((
      ClientRouting::Broadcast,
      std::sync::Arc::new(daemon_closing_shutdown_event()),
    ));
    let supervisor = Arc::clone(self);
    tokio::spawn(async move {
      supervisor.ensure_shutdown_started().await;
    });
    true
  }
}

#[cfg(test)]
#[path = "signals_shutdown_tests.rs"]
mod tests;
