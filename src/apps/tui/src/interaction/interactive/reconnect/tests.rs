use super::*;
use eukhe_client::saved_sessions::{DaemonLauncher, SharedDaemonLauncher};
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct OlderLauncher {
  attempts: Arc<AtomicUsize>,
  notice: String,
}

impl DaemonLauncher for OlderLauncher {
  fn ensure(&self) -> impl Future<Output = anyhow::Result<()>> + Send {
    self.attempts.fetch_add(1, Ordering::SeqCst);
    let notice = self.notice.clone();
    async move { Err(eukhe_client::daemon_build::PermanentDaemonError(notice).into()) }
  }
}

/// A launcher that refuses with the older-client notice stops the
/// reconnect driver immediately and keeps the notice text.
#[tokio::test]
async fn an_older_client_launcher_error_stops_reconnect_with_its_notice() {
  let attempts = Arc::new(AtomicUsize::new(0));
  let notice = eukhe_client::daemon_build::older_client_notice(
    eukhe_client::daemon_build::Build::THIS,
    eukhe_client::daemon_build::Build {
      version: "99.0.0",
      id: "newer-daemon",
    },
  );
  let launcher = OlderLauncher {
    attempts: Arc::clone(&attempts),
    notice: notice.clone(),
  };
  let Err(error) = connect_attempt(
    Some(SharedDaemonLauncher::new(launcher)),
    std::path::Path::new("/tmp/eukhe-reconnect-never-listens.sock"),
  )
  .await
  else {
    panic!("the older-client launcher error must fail the attempt");
  };
  assert_eq!(attempts.load(Ordering::SeqCst), 1);
  match ReconnectLoop::start_lost().fail_connect(&error) {
    FailureAction::Stop { notice: shown } => assert_eq!(shown, notice),
    FailureAction::Retry { .. } => panic!("the older-client error must stop retries"),
  }
}

/// A transient failure still advances the retry and carries its text.
#[tokio::test]
async fn a_transient_connect_failure_retries_with_its_text() {
  let error = anyhow::anyhow!("connection refused: peer is older than the running daemon");
  match ReconnectLoop::start_lost().fail_connect(&error) {
    FailureAction::Retry { state, notice } => {
      assert_eq!(state.failed_connects, 1);
      assert!(notice.contains("connection refused"));
    }
    FailureAction::Stop { .. } => panic!("a refused connect must retry"),
  }
}
