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
mod tests {
  use super::*;

  fn build<'a>(version: &'a str, id: &'a str) -> Build<'a> {
    Build { version, id }
  }

  #[test]
  fn the_banner_table_is_the_ts_table() {
    let banners = [
      reconnect_banner(build("1.2.3", "a"), build("1.2.3", "a")),
      reconnect_banner(build("1.2.3", "a"), build("2.0.0", "b")),
      reconnect_banner(build("1.2.3-beta.1", "a"), build("1.2.3", "b")),
      reconnect_banner(build("1.2.3", "a"), build("1.2.3-beta.1", "b")),
      reconnect_banner(build("0.10.40", "a"), build("0.9.9-main.46", "b")),
      reconnect_banner(build("0.9.9-main.46", "a"), build("0.10.40", "b")),
    ];
    assert_eq!(
            banners,
            [
                ("Daemon restarted (v1.2.3) - reconnected".to_string(), StatusKind::Info),
                ("Daemon restarted (v2.0.0), this window still runs v1.2.3 - restart the window to pick up the update.".to_string(), StatusKind::Warning),
                ("Daemon restarted (v1.2.3), this window still runs v1.2.3-beta.1 - restart the window to pick up the update.".to_string(), StatusKind::Warning),
                ("Daemon restarted (v1.2.3-beta.1), this window runs v1.2.3.".to_string(), StatusKind::Info),
                ("Daemon restarted (v0.9.9-main.46), this window runs v0.10.40.".to_string(), StatusKind::Info),
                ("Daemon restarted (v0.10.40), this window still runs v0.9.9-main.46 - restart the window to pick up the update.".to_string(), StatusKind::Warning),
            ]
        );
  }

  #[test]
  fn another_build_of_this_version_is_named_in_the_banner() {
    let another_build_banner = "Daemon restarted (v1.2.3 (another build)), this window still runs v1.2.3 - restart the window to pick up the update.";
    assert_eq!(
      reconnect_banner(build("1.2.3", "a"), build("1.2.3", "b")),
      (another_build_banner.to_string(), StatusKind::Warning)
    );
  }
}
