use std::io::ErrorKind;
use std::time::Duration;

use eukhe_types::platform::transport::TransportListener;

use super::{anyhow, Arc, Ordering, Result, Supervisor};

pub(super) const BACKOFF: Duration = Duration::from_secs(1);

pub(super) const GIVE_UP_AFTER: u32 = 60;

pub(super) const RECOVERABLE_STORM_AFTER: u32 = 8;

async fn retry_backoff(supervisor: &Supervisor) {
  tokio::select! {
      () = tokio::time::sleep(BACKOFF) => {}
      () = supervisor.shutdown_notify.notified() => {}
  }
}

/// # Errors
pub(super) async fn serve(
  supervisor: &Arc<Supervisor>,
  listener: Box<dyn TransportListener>,
) -> Result<()> {
  let mut consecutive_failures = 0u32;
  let mut recoverable_streak = 0u32;
  while !supervisor.accept_exit.load(Ordering::SeqCst) {
    let stream = tokio::select! {
        accepted = listener.accept() => match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                if supervisor.shutting_down.load(Ordering::SeqCst) {
                    continue;
                }
                if matches!(
                    error.kind(),
                    ErrorKind::ConnectionAborted
                        | ErrorKind::ConnectionReset
                        | ErrorKind::Interrupted
                ) {
                    supervisor.log_line(&format!(
                        "supervisor accept error (recoverable), retrying: {error}"
                    ));
                    recoverable_streak += 1;
                    if recoverable_streak >= RECOVERABLE_STORM_AFTER {
                        retry_backoff(supervisor).await;
                        recoverable_streak = 0;
                    }
                    continue;
                }
                recoverable_streak = 0;
                consecutive_failures += 1;
                if consecutive_failures >= GIVE_UP_AFTER {
                    supervisor.log_line(&format!(
                        "supervisor accept failed {GIVE_UP_AFTER} times in a row, giving up: {error}"
                    ));
                    return Err(anyhow!("supervisor accept: {error}"));
                }
                supervisor.log_line(&format!(
                    "supervisor accept error {consecutive_failures}/{GIVE_UP_AFTER}, retrying: {error}"
                ));
                retry_backoff(supervisor).await;
                continue;
            }
        },
        () = supervisor.shutdown_notify.notified() => continue,
    };
    consecutive_failures = 0;
    recoverable_streak = 0;
    let supervisor = Arc::clone(supervisor);
    tokio::spawn(async move {
      if let Err(error) = supervisor.handle_client(stream).await {
        eprintln!("eukhe-daemon client connection error: {error:#}");
      }
    });
  }
  Ok(())
}

#[cfg(test)]
#[path = "accept_loop_tests.rs"]
mod tests;
