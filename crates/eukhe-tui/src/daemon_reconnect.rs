use crate::chat::StatusKind;
use eukhe_client::daemon_build::{relation, Build, Relation};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RecoveryKind {
  Lost,
  Shutdown,
}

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
