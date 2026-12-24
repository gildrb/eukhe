use super::{mpsc, AgentView, DaemonClient, DaemonClientEvent, Duration, RecoveryKind, SessionUi};
use anyhow::Context as _;

pub(super) type ReconnectConnect = tokio::sync::oneshot::Receiver<
  anyhow::Result<(DaemonClient, mpsc::UnboundedReceiver<DaemonClientEvent>)>,
>;

const RECONNECT_WINDOW: Duration = Duration::from_mins(10);

const LOST_FIRST_ATTEMPT_MS: u64 = 1_000;

const LOST_RELAUNCH_LATEST_MS: u64 = LOST_FIRST_ATTEMPT_MS
  + eukhe_client::daemon_client::CONNECT_TIMEOUT_MS
  + eukhe_client::daemon_client::HELLO_TIMEOUT_MS;

const _: () =
  assert!(LOST_RELAUNCH_LATEST_MS <= eukhe_types::daemon::timing::CLIENT_RELAUNCH_WITHIN_MS);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ConnectLeg {
  Connect,
  RelaunchThenConnect,
}

pub(super) fn connect_leg(kind: RecoveryKind, failed_connects: u32) -> ConnectLeg {
  match kind {
    RecoveryKind::Lost if failed_connects > 0 => ConnectLeg::RelaunchThenConnect,
    RecoveryKind::Lost | RecoveryKind::Shutdown => ConnectLeg::Connect,
  }
}

pub(super) async fn connect_attempt(
  launcher: Option<eukhe_client::saved_sessions::SharedDaemonLauncher>,
  socket_path: &std::path::Path,
) -> anyhow::Result<(DaemonClient, mpsc::UnboundedReceiver<DaemonClientEvent>)> {
  if let Some(launcher) = launcher {
    launcher
      .ensure()
      .await
      .context("relaunch the Eukhe daemon")?;
  }
  DaemonClient::connect(socket_path).await
}

pub(super) enum FailureAction {
  Stop {
    notice: String,
  },
  Retry {
    state: ReconnectLoop,
    notice: String,
  },
}

impl ReconnectLoop {
  pub(super) fn fail_connect(mut self, error: &anyhow::Error) -> FailureAction {
    if let Some(notice) = eukhe_client::daemon_build::permanent_daemon_error(error) {
      return FailureAction::Stop { notice };
    }
    self.failed_connects += 1;
    FailureAction::Retry {
      state: self.next_attempt(),
      notice: format!("could not reconnect to the Eukhe daemon: {error:#} -- retrying..."),
    }
  }
}

const RECONNECT_BACKOFF_MAX: Duration = Duration::from_secs(10);

pub(super) const DAEMON_SHUTDOWN_RECONNECT_WINDOW: Duration = Duration::from_secs(60);

pub(super) const SHUTDOWN_RECONNECT_RETRY: Duration = Duration::from_millis(100);

const SESSION_RECONNECT_WINDOW: Duration = Duration::from_mins(1);
const SESSION_RECONNECT_WINDOW_ENV: &str = "EUKHE_TEST_SESSION_RECONNECT_WINDOW_MS";
const SESSION_RECONNECT_BACKOFF_MAX: Duration = Duration::from_secs(2);

pub(super) struct SessionReconnect {
  pub(super) active_session_id: String,
  pub(super) deadline: tokio::time::Instant,
  pub(super) next_attempt: tokio::time::Instant,
  delay: Duration,
}

impl SessionReconnect {
  pub(super) fn start(active_session_id: &str) -> Self {
    let window = std::env::var(SESSION_RECONNECT_WINDOW_ENV)
      .ok()
      .and_then(|ms| ms.parse().ok())
      .map_or(SESSION_RECONNECT_WINDOW, Duration::from_millis);
    SessionReconnect {
      active_session_id: active_session_id.to_string(),
      deadline: tokio::time::Instant::now() + window,
      next_attempt: tokio::time::Instant::now(),
      delay: Duration::from_millis(100),
    }
  }

  pub(super) fn next_attempt(mut self) -> Self {
    self.delay = (self.delay * 2).min(SESSION_RECONNECT_BACKOFF_MAX);
    self.next_attempt = tokio::time::Instant::now() + self.delay;
    self
  }
}

pub(super) async fn retry_session_attach(
  session: &mut SessionUi,
  view: &mut AgentView,
  state: SessionReconnect,
) -> Option<SessionReconnect> {
  if state.active_session_id != session.active_session_id {
    return None;
  }
  let Err(error) = session
    .reattach_session(crate::session_ui::ReattachBy::ActiveId, view)
    .await
  else {
    return None;
  };
  if tokio::time::Instant::now() <= state.deadline {
    return Some(state.next_attempt());
  }
  session.error_row(&format!("Daemon reconnection failed: {error}"), view);
  session.reconnection_failed = Some(error);
  session.dirty = true;
  None
}

pub(super) fn close_expired_recovery(
  session: &mut SessionUi,
  view: &mut AgentView,
  kind: RecoveryKind,
) {
  match kind {
    RecoveryKind::Shutdown => {
      session.note(
                "The Eukhe daemon shut down while this window was attached. The session transcript remains saved; restart Eukhe and reopen it from Agents View.",
                view,
            );
    }
    RecoveryKind::Lost => {
      session.note(
        "could not reconnect to the daemon within 10 minutes -- run `eukhe attach` to resume.",
        view,
      );
    }
  }
}

pub(super) struct ReconnectLoop {
  pub(super) deadline: tokio::time::Instant,
  pub(super) next_attempt: tokio::time::Instant,
  pub(super) delay: Duration,
  pub(super) kind: RecoveryKind,
  pub(super) failed_connects: u32,
  pub(super) last_error: Option<String>,
}

impl ReconnectLoop {
  pub(super) fn start_lost() -> Self {
    let delay = Duration::from_millis(LOST_FIRST_ATTEMPT_MS);
    ReconnectLoop {
      deadline: tokio::time::Instant::now() + RECONNECT_WINDOW,
      next_attempt: tokio::time::Instant::now() + delay,
      delay,
      kind: RecoveryKind::Lost,
      failed_connects: 0,
      last_error: None,
    }
  }

  pub(super) fn start_shutdown() -> Self {
    ReconnectLoop {
      deadline: tokio::time::Instant::now() + DAEMON_SHUTDOWN_RECONNECT_WINDOW,
      next_attempt: tokio::time::Instant::now() + SHUTDOWN_RECONNECT_RETRY,
      delay: SHUTDOWN_RECONNECT_RETRY,
      kind: RecoveryKind::Shutdown,
      failed_connects: 0,
      last_error: None,
    }
  }

  pub(super) fn next_attempt(mut self) -> Self {
    if !matches!(self.kind, RecoveryKind::Shutdown) {
      self.delay = (self.delay * 2).min(RECONNECT_BACKOFF_MAX);
    }
    self.next_attempt = tokio::time::Instant::now() + self.delay;
    self
  }
}

pub(super) fn arm_shutdown_recovery(
  session: &mut SessionUi,
  view: &mut AgentView,
  reconnect: &mut Option<ReconnectLoop>,
  session_reconnect: &mut Option<SessionReconnect>,
) -> bool {
  if reconnect.is_some() || session.daemon_closing_notice.as_deref() != Some("shutdown") {
    return false;
  }
  session.note_as(
    "the Eukhe daemon shut down; waiting for it to come back...",
    crate::chat::StatusKind::Warning,
    view,
  );
  *session_reconnect = None;
  *reconnect = Some(ReconnectLoop::start_shutdown());
  session.dirty = true;
  true
}

#[cfg(test)]
mod tests {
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
      async move { Err(anyhow::anyhow!("{notice}")) }
    }
  }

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

  #[tokio::test]
  async fn a_transient_connect_failure_retries_with_its_text() {
    let error = anyhow::anyhow!("connection refused");
    match ReconnectLoop::start_lost().fail_connect(&error) {
      FailureAction::Retry { state, notice } => {
        assert_eq!(state.failed_connects, 1);
        assert!(notice.contains("connection refused"));
      }
      FailureAction::Stop { .. } => panic!("a refused connect must retry"),
    }
  }
}
