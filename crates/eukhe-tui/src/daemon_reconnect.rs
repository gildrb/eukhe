use crate::chat::StatusKind;
use eukhe_client::daemon_build::{relation, Build, Relation};

/// The reconnect driver that owns the run: which daemon closing armed it
/// decides the backoff and the expiry row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecoveryKind {
  /// An unexpected connection loss with no notice: a daemon hiccup --
  /// doubling backoff inside the reconnect window, its own expiry row.
  Lost,
  /// TS #2458 `reconnectAfterShutdown`: the daemon announced its
  /// closing. The pane waits bounded for it to come back on the same
  /// socket path and never relaunches it (an explicit stop stays
  /// stopped); the expiry is the saved-transcript close.
  Shutdown,
}

/// TS #2458 `formatDaemonReconnectBanner`: the row a recovered window
/// shows, from this window's build (`client`) and the restarted daemon's
/// build (`daemon`, [`DaemonClient::daemon_build`](eukhe_client::daemon_client::DaemonClient::daemon_build)),
/// in the order of [`eukhe_client::daemon_build`]. The row is version-honest: a
/// daemon that is not older than this window names the mismatch (the user
/// restarts the window to pick the update up), while an older daemon
/// reports without the advice (restarting this window would pick up
/// nothing).
pub(crate) fn reconnect_banner(client: Build<'_>, daemon: Build<'_>) -> (String, StatusKind) {
  let (client_version, daemon_version) = (client.version, daemon.version);
  match relation(client, daemon) {
        Relation::Same => (
            format!("Daemon restarted (v{client_version}) - reconnected"),
            StatusKind::Info,
        ),
        Relation::Older => (
            format!("Daemon restarted (v{daemon_version}), this window runs v{client_version}."),
            StatusKind::Info,
        ),
        Relation::Newer => (
            format!("Daemon restarted (v{daemon_version}), this window still runs v{client_version} - restart the window to pick up the update."),
            StatusKind::Warning,
        ),
        Relation::Other => (
            format!("Daemon restarted (v{daemon_version} (another build)), this window still runs v{client_version} - restart the window to pick up the update."),
            StatusKind::Warning,
        ),
    }
}

#[cfg(test)]
#[path = "daemon_reconnect_tests.rs"]
mod tests;
