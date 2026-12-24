use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use eukhe_client::daemon_build::{
  kept_daemon_notice, permanent_daemon_error, relation, Build, Relation,
};
use eukhe_client::daemon_client::{DaemonClient, DaemonClientEvent};
use eukhe_client::saved_sessions::{
  attach, create_resident, list_root_sessions, CreatedSession, SessionDir,
};
use eukhe_types::daemon::{DaemonClientKind, DaemonCommand};
use serde_json::{Map, Value};
use tokio::sync::{mpsc, watch};

use crate::sessions::{SavedSession, SessionRef};
use eukhe_client::saved_sessions::DaemonLauncher;

pub(crate) fn reconnect_delay(last: Option<Duration>) -> Duration {
  eukhe_bend::decide(
    eukhe_bend::Entry::GatewayBackoff,
    |writer| {
      writer.optional(last, |writer, delay| {
        writer.nat(u64::try_from(delay.as_millis()).unwrap_or(u64::MAX))
      });
    },
    |reader| reader.nat().map(Duration::from_millis),
  )
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Binding {
  pub(crate) session: SessionRef,
  pub(crate) active_session_id: String,
  pub(crate) create_config: Value,
}

pub(crate) struct Opened {
  pub(crate) binding: Binding,
  pub(crate) streaming: bool,
}

pub(crate) fn stop_for_daemon_build(daemon: Build<'_>) -> bool {
  matches!(
    relation(Build::THIS, daemon),
    Relation::Newer | Relation::Other
  )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reconnect {
  Connected,
  OtherBuild,
  ShuttingDown,
}

pub(crate) struct Link<L> {
  socket_path: PathBuf,
  launcher: L,
  shutdown: watch::Receiver<bool>,
  pub(crate) client: DaemonClient,
  pub(crate) events: mpsc::UnboundedReceiver<DaemonClientEvent>,
  pub(crate) reader_dead: watch::Receiver<bool>,
}

type Connection = (DaemonClient, mpsc::UnboundedReceiver<DaemonClientEvent>);

#[tracing::instrument(skip_all, fields(socket = %socket_path.display()))]
async fn connect_daemon(socket_path: &Path) -> anyhow::Result<Connection> {
  let (client, events) = DaemonClient::connect(socket_path)
    .await
    .context("connect to the eukhe daemon")?;
  if let Some(notice) = kept_daemon_notice(Build::THIS, client.daemon_build()) {
    tracing::warn!("{notice}");
  }
  Ok((client, events))
}

async fn ensure_connection(
  launcher: &impl DaemonLauncher,
  socket_path: &Path,
) -> anyhow::Result<Connection> {
  launcher.ensure().await.context("start the eukhe daemon")?;
  connect_daemon(socket_path).await
}

impl<L: DaemonLauncher> Link<L> {
  /// # Errors
  #[tracing::instrument(skip_all, fields(socket = %socket_path.display()))]
  pub(crate) async fn connect(
    socket_path: PathBuf,
    launcher: L,
    shutdown: watch::Receiver<bool>,
  ) -> anyhow::Result<Self> {
    let (client, events) = ensure_connection(&launcher, &socket_path).await?;
    Ok(Self {
      socket_path,
      launcher,
      shutdown,
      reader_dead: client.reader_dead(),
      client,
      events,
    })
  }

  pub(crate) fn is_dead(&self) -> bool {
    *self.reader_dead.borrow() || self.reader_dead.has_changed().is_err()
  }

  fn install(&mut self, (client, events): Connection) {
    self.client.close();
    self.reader_dead = client.reader_dead();
    self.client = client;
    self.events = events;
    tracing::info!("reconnected to the daemon");
  }

  #[tracing::instrument(skip_all)]
  pub(crate) async fn reconnect(&mut self) -> Reconnect {
    let mut delay = reconnect_delay(None);
    loop {
      if *self.shutdown.borrow() {
        return Reconnect::ShuttingDown;
      }
      match ensure_connection(&self.launcher, &self.socket_path).await {
        Ok(connection) => {
          if stop_for_daemon_build(connection.0.daemon_build()) {
            tracing::info!(
                            version = connection.0.daemon_build().version,
                            "a daemon of another eukhe build runs; the gateway stops so its service restarts it on that build"
                        );
            connection.0.close();
            return Reconnect::OtherBuild;
          }
          self.install(connection);
          return Reconnect::Connected;
        }
        Err(error) => {
          if let Some(notice) = permanent_daemon_error(&error) {
            tracing::error!(
                %notice,
                "the daemon cannot be replaced by this gateway's build; stopping"
            );
            return Reconnect::OtherBuild;
          }
          tracing::warn!(
              error = %format!("{error:#}"),
              retry_ms = delay.as_millis(),
              "daemon reconnect failed"
          );
          tokio::select! {
              () = tokio::time::sleep(delay) => {}
              _ = self.shutdown.changed() => return Reconnect::ShuttingDown,
          }
          delay = reconnect_delay(Some(delay));
        }
      }
    }
  }

  /// # Errors
  #[tracing::instrument(skip_all)]
  pub(crate) async fn try_reconnect(&mut self) -> anyhow::Result<()> {
    let connection = connect_daemon(&self.socket_path).await?;
    self.install(connection);
    Ok(())
  }

  /// # Errors
  #[tracing::instrument(skip_all)]
  pub(crate) async fn root_sessions(
    &self,
    session_dir: &Path,
    cwd: &Path,
  ) -> anyhow::Result<Vec<SavedSession>> {
    list_root_sessions(&self.client, SessionDir::At(session_dir), cwd).await
  }

  /// # Errors
  #[tracing::instrument(skip(self, create_config))]
  pub(crate) async fn open(
    &self,
    session_path: Option<&str>,
    create_config: Value,
  ) -> anyhow::Result<Opened> {
    let CreatedSession {
      active_session_id,
      session_id,
      session_file,
    } = create_resident(
      &self.client,
      session_path.map(str::to_string),
      create_config.clone(),
    )
    .await?;
    let session = SessionRef {
      id: session_id,
      path: session_file,
    };
    let attached = attach(&self.client, &active_session_id, DaemonClientKind::Gateway).await?;
    let streaming = attached
      .pointer("/snapshot/state/isStreaming")
      .and_then(Value::as_bool)
      .context("the attach snapshot has no isStreaming state")?;
    tracing::info!(session = %session.path, %active_session_id, "attached");
    Ok(Opened {
      binding: Binding {
        session,
        active_session_id,
        create_config,
      },
      streaming,
    })
  }

  /// # Errors
  #[tracing::instrument(skip(self))]
  pub(crate) async fn detach(&self, active_session_id: &str) -> anyhow::Result<()> {
    self
      .client
      .request_ok(DaemonCommand::Detach {
        id: None,
        active_session_id: Some(active_session_id.to_string()),
        reason: None,
        rest: Map::default(),
      })
      .await
      .with_context(|| format!("detach from {active_session_id}"))?;
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_core_decides_the_reconnect_wait() {
    assert_eq!(
      [
        reconnect_delay(None),
        reconnect_delay(Some(Duration::from_millis(250))),
        reconnect_delay(Some(Duration::from_secs(8))),
      ],
      [
        Duration::from_millis(250),
        Duration::from_millis(500),
        Duration::from_secs(10),
      ]
    );
  }
}
