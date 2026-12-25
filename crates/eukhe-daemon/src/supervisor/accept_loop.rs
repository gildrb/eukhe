use std::io::ErrorKind;
use std::time::Duration;

use eukhe_types::platform::transport::TransportListener;

use super::{anyhow, Arc, Ordering, Result, Supervisor};

/// The backoff before retrying a non-recoverable accept error (Codex
/// parity: the control-socket acceptor sleeps 1s between retries).
pub(super) const BACKOFF: Duration = Duration::from_secs(1);

/// Consecutive non-recoverable accept failures the loop survives; the
/// [`GIVE_UP_AFTER`]-th escalates the transport error out of `run`.
///
/// Sixty 1s-backoff retries keep the supervisor alive through transient
/// fd-pressure storms, while a listener that failed every accept for a
/// solid minute is permanently broken: a deaf supervisor holding the
/// socket-path bind singleton is worse than a dead one - it blocks a
/// fresh supervisor from serving the socket. Any accepted connection
/// resets the count; recoverable transport noise neither spends nor
/// resets it.
pub(super) const GIVE_UP_AFTER: u32 = 60;

/// Consecutive recoverable accept errors after which the loop takes the
/// same backoff. Scattered transport noise retries immediately (Codex
/// parity), but a stream of immediately-ready recoverable errors must
/// not spin the loop hot or flood the log: after this many, one
/// [`BACKOFF`] sleep bounds the loop to a handful of retries and log
/// lines per second (the log's rotation bounds the disk side).
pub(super) const RECOVERABLE_STORM_AFTER: u32 = 8;

/// The 1s pause between retries, ended early by a shutdown wake: the
/// loop may not hold the daemon exit (and the socket-path release
/// behind it) hostage to the full backoff. Both wake sites store the
/// accept-loop exit flag before the notify, so a consumed wake always
/// means the loop is exiting.
async fn retry_backoff(supervisor: &Supervisor) {
  tokio::select! {
      () = tokio::time::sleep(BACKOFF) => {}
      () = supervisor.shutdown_notify.notified() => {}
  }
}

/// Serve clients until `begin_shutdown` completes its stop pass and
/// sets the accept-loop exit flag.
///
/// Owns the bound listener: every return path drops it, so the listener
/// is closed before the caller's exit cleanup runs (the TS graceful-
/// shutdown order - daemon-supervisor.ts:7436-7491 awaits the "daemon
/// server" close step, then runs the "daemon socket" cleanup step). A
/// live listener at the socket path after this returns can only be a
/// successor's, which is what makes the cleanup's liveness probe sound.
///
/// # Errors
///
/// Returns the transport's accept error once [`GIVE_UP_AFTER`]
/// consecutive non-recoverable accept failures exhaust the give-up
/// budget; the caller exits the process, releasing the socket bind.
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
                // The hard error's own backoff cools the storm
                // streak too, like any other wait.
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
        // begin_shutdown fired: loop back and fall out of the loop.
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
