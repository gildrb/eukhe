use std::time::Duration;

use super::{json, Arc, ClientRouting, Ordering, Supervisor, Value};

/// How long the initiating client's response write may hold the stop pass:
/// a client that stops reading must not leave the daemon half-shut down.
/// The healthy path writes the response and `daemon_closing` lines, then
/// starts the pass itself; this watchdog only fires when that write stalls.
const SHUTDOWN_RESPONSE_GRACE: Duration = Duration::from_secs(1);
const STOP_TOMBSTONE_ATTEMPTS: u32 = 3;
const STOP_TOMBSTONE_RETRY_DELAY: Duration = Duration::from_millis(100);
const SHUTDOWN_RETRY_DELAY: Duration = Duration::from_secs(1);

/// The `daemon_closing` frame (the shutdown command's and the OS-signal
/// drain's shared spelling): every connected client learns the daemon is
/// going down for a shutdown, the spelling the TUI reconnects attached
/// windows on.
pub(super) fn daemon_closing_shutdown_event() -> Value {
  json!({ "type": "daemon_closing", "reason": "shutdown" })
}

impl Supervisor {
  /// Run the one terminal stop pass, whichever connection first reaches it.
  ///
  /// The shutdown command sets `shutting_down` synchronously, but the stop
  /// pass still has to start even if its initiating client disconnects or
  /// the response write fails. `shutdown_started` is the one-owner gate:
  /// the first caller runs `begin_shutdown`; every later observer returns
  /// immediately instead of duplicating the worker stops.
  pub(super) async fn ensure_shutdown_started(self: &Arc<Self>) {
    if self.shutdown_started.swap(true, Ordering::SeqCst) {
      return;
    }
    self.begin_shutdown().await;
  }

  /// Start the stop pass after a bounded response-write grace when the
  /// initiating connection has not reached its own post-write call.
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
                    match self.persist_stop_tombstone(&resident, crate::stop_cleanup::StopIntent::Archive).await {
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

  /// The OS-signal drain step (SIGTERM/SIGINT; the loop in
  /// `crate::signal_drain` runs this once per received signal): the
  /// first signal enters the graceful drain, and any later signal - or
  /// one that finds a client-command shutdown already in flight -
  /// force-exits instead.
  ///
  /// The gate flips synchronously, so from this moment every later
  /// client command is refused at the dispatch gate and every create
  /// at the launch gate; the connected clients get the same
  /// `daemon_closing` event the shutdown command broadcasts. The
  /// terminal stop pass then runs in the background
  /// ([`Self::ensure_shutdown_started`]): each resident worker gets its
  /// routed `shutdown` - the worker's handler is the flush barrier, so
  /// the in-flight turn aborts and settles before the worker exits -
  /// and a worker that misses the route gets the identity-gated
  /// SIGTERM → SIGKILL escalation instead of lingering in the
  /// supervisor-lost window.
  ///
  /// Returns `true` when this call started the drain (the signal loop
  /// keeps waiting for the force signal); `false` when a drain or
  /// shutdown was already in flight (the caller is the forced exit).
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
