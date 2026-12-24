use std::future::Future;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context as _, Result};
use eukhe_types::daemon::timing::DAEMON_STARTUP_TIMEOUT_MS;
use eukhe_types::daemon::{DaemonCommand, IDLE_SHUTDOWN_CAPABILITY};

use crate::daemon_build::{
  kept_daemon_notice, older_client_notice, replacement_verdict, Build, Caller, Relation,
  Replacement, Wire,
};
use crate::daemon_client::{is_foreign_daemon, DaemonClient};
use crate::saved_sessions::DaemonLauncher;

const DAEMON_PROBE_INTERVAL_MS: u64 = 1;

const RELEASE_PROBE_TIMEOUT: Duration = Duration::from_millis(250);

const RELEASE_PROBE_INTERVAL: Duration = Duration::from_millis(25);

const STARTUP_OUTPUT_LIMIT: usize = 16 * 1024;

const STARTUP_OUTPUT_WAIT: Duration = Duration::from_secs(1);

const EXITED_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DaemonReady {
  Current,
  Kept { notice: String },
}

impl DaemonReady {
  fn using(client: Build<'_>, daemon: Build<'_>) -> Self {
    kept_daemon_notice(client, daemon).map_or(Self::Current, |notice| Self::Kept { notice })
  }

  #[must_use]
  pub fn notice(self) -> Option<String> {
    match self {
      Self::Current => None,
      Self::Kept { notice } => Some(notice),
    }
  }
}

pub trait SocketTakeover: Send + Sync {
  fn shutdown_wait(&self) -> Duration;

  /// # Errors
  fn stop_holder(&self, socket_path: &Path, why: &str) -> impl Future<Output = Result<()>> + Send;

  fn tell(&self, line: &str);
}

enum NoTakeover {}

impl SocketTakeover for NoTakeover {
  fn shutdown_wait(&self) -> Duration {
    match *self {}
  }

  #[allow(clippy::unused_async_trait_impl)]
  async fn stop_holder(&self, _socket_path: &Path, _why: &str) -> Result<()> {
    match *self {}
  }

  fn tell(&self, _line: &str) {
    match *self {}
  }
}

enum Start<'a, T> {
  Background,
  Interactive(&'a T),
}

#[derive(Clone, Copy)]
enum Protocol {
  Compatible,
  Incompatible,
}

enum DaemonProbe {
  Absent,
  Answered {
    client: Box<DaemonClient>,
    protocol: Protocol,
  },
  Foreign(String),
  Unresponsive(String),
}

pub(crate) enum IdleStop {
  Stopped,
  Busy,
}

impl IdleStop {
  pub(crate) async fn after_wait(socket: &Path, wait: Duration) -> Self {
    if socket_released(socket, wait).await {
      Self::Stopped
    } else {
      Self::Busy
    }
  }
}

impl DaemonClient {
  pub(crate) async fn request_shutdown(
    &self,
    if_idle: Option<bool>,
  ) -> Result<eukhe_types::daemon::DaemonResponse> {
    self
      .request(DaemonCommand::Shutdown {
        id: None,
        force: None,
        if_idle,
        rest: serde_json::Map::default(),
      })
      .await
  }
}

pub(crate) enum IdleAnswer {
  NotOffered,
  Agreed,
  Refused,
  Unanswered,
}

pub(crate) async fn ask_idle_shutdown(client: &DaemonClient) -> IdleAnswer {
  if !client.supports_server_capability(IDLE_SHUTDOWN_CAPABILITY) {
    return IdleAnswer::NotOffered;
  }
  match client.request_shutdown(/*if_idle*/ Some(true)).await {
    Ok(response) if response.success => IdleAnswer::Agreed,
    Ok(_) => IdleAnswer::Refused,
    Err(_) => IdleAnswer::Unanswered,
  }
}

enum Handoff {
  Freed,
  Kept,
  Changed,
}

enum Reprobe {
  Same(Box<DaemonClient>),
  Gone,
  Changed,
}

const WORK_POLL_INTERVAL: Duration = Duration::from_secs(1);

type SpawnCheck = Box<dyn Fn(&Path) -> Result<()> + Send + Sync>;

#[derive(Debug)]
pub struct Launched {
  pub ready: DaemonReady,
  pub spawned: Option<Child>,
}

pub struct ProcessLauncher {
  command: Mutex<Command>,
  socket_path: PathBuf,
  stop_hint: String,
  spawn_check: Option<SpawnCheck>,
}

impl ProcessLauncher {
  #[must_use]
  pub fn new(
    mut command: Command,
    socket_path: impl Into<PathBuf>,
    stop_hint: impl Into<String>,
  ) -> Self {
    command.stdin(Stdio::null()).stdout(Stdio::null());
    eukhe_types::platform::process::request_new_session(&mut command);
    eukhe_types::platform::process::request_startup_stderr(&mut command);
    Self {
      command: Mutex::new(command),
      socket_path: socket_path.into(),
      stop_hint: stop_hint.into(),
      spawn_check: None,
    }
  }

  #[must_use]
  pub fn with_spawn_check(
    mut self,
    check: impl Fn(&Path) -> Result<()> + Send + Sync + 'static,
  ) -> Self {
    self.spawn_check = Some(Box::new(check));
    self
  }

  #[must_use]
  pub fn tied_to_caller(mut self) -> Self {
    self
      .command
      .get_mut()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .stdin(Stdio::piped());
    self
  }

  #[must_use]
  pub fn socket_path(&self) -> &Path {
    &self.socket_path
  }

  /// # Errors
  pub async fn ensure_background(&self, client: Build<'_>) -> Result<DaemonReady> {
    self
      .launch_background(client)
      .await
      .map(|launched| launched.ready)
  }

  /// # Errors
  pub async fn launch_background(&self, client: Build<'_>) -> Result<Launched> {
    self.ensure(client, Start::<NoTakeover>::Background).await
  }

  /// # Errors
  pub async fn ensure_interactive(
    &self,
    client: Build<'_>,
    takeover: &impl SocketTakeover,
  ) -> Result<DaemonReady> {
    self
      .launch_interactive(client, takeover)
      .await
      .map(|launched| launched.ready)
  }

  /// # Errors
  pub async fn launch_interactive(
    &self,
    client: Build<'_>,
    takeover: &impl SocketTakeover,
  ) -> Result<Launched> {
    self.ensure(client, Start::Interactive(takeover)).await
  }

  async fn ensure<T: SocketTakeover>(
    &self,
    client: Build<'_>,
    start: Start<'_, T>,
  ) -> Result<Launched> {
    let socket_path = self.socket_path.as_path();
    let caller = match start {
      Start::Background => Caller::Background,
      Start::Interactive(takeover) => {
        self.retire_legacy_daemon(client, takeover).await;
        Caller::Interactive
      }
    };
    let replaced = loop {
      match probe_daemon(socket_path).await {
        DaemonProbe::Absent => break None,
        DaemonProbe::Foreign(reason) | DaemonProbe::Unresponsive(reason) => match start {
          Start::Interactive(takeover) => {
            takeover.stop_holder(socket_path, &reason).await?;
            break None;
          }
          Start::Background => return Err(self.incompatible(&reason)),
        },
        DaemonProbe::Answered {
          client: daemon_client,
          protocol,
        } => {
          let daemon = daemon_client.daemon_build();
          let verdict = replacement_verdict(client, daemon, caller);
          let (Replacement::Replace, Start::Interactive(takeover)) = (verdict, &start) else {
            let outcome = match protocol {
              Protocol::Compatible => Ok(DaemonReady::using(client, daemon)),
              Protocol::Incompatible if verdict == Replacement::Keep(Relation::Newer) => {
                Err(anyhow!("{}", older_client_notice(client, daemon)))
              }
              Protocol::Incompatible => Err(self.incompatible("it is not replaced by this start")),
            };
            daemon_client.close();
            return outcome.map(Launched::found);
          };
          match self
            .hand_off(client, &daemon_client, protocol, *takeover)
            .await?
          {
            Handoff::Freed => break Some((*takeover, daemon.version.to_string())),
            Handoff::Kept => {
              return Ok(Launched::found(DaemonReady::using(client, daemon)));
            }
            Handoff::Changed => {}
          }
        }
      }
    };
    if let Some(check) = &self.spawn_check {
      check(socket_path)?;
    }
    let supervisor = self.spawn()?;
    let launched = self.await_spawned(client, supervisor).await?;
    if let Some((takeover, version)) = replaced {
      takeover.tell(&format!(
                "Replaced the background service (eukhe {version}) with eukhe {}; its sessions resume here.",
                client.version
            ));
    }
    Ok(launched)
  }

  async fn hand_off(
    &self,
    client: Build<'_>,
    first: &DaemonClient,
    protocol: Protocol,
    takeover: &impl SocketTakeover,
  ) -> Result<Handoff> {
    let socket_path = self.socket_path.as_path();
    let daemon = first.daemon_build();
    let daemon_version = daemon.version;
    let mut told = false;
    let mut again: Option<Box<DaemonClient>> = None;
    loop {
      let daemon_client = again.as_deref().unwrap_or(first);
      let work = crate::daemon_work::in_flight(daemon_client).await;
      let was_idle = work.is_empty();
      if was_idle {
        if let IdleStop::Stopped = self
          .stop_daemon_if_idle(socket_path, daemon_client, takeover)
          .await?
        {
          return Ok(Handoff::Freed);
        }
      } else {
        if let Protocol::Compatible = protocol {
          daemon_client.close();
          return Ok(Handoff::Kept);
        }
        if !told {
          takeover.tell(&format!(
                    "Waiting for the background service (eukhe {daemon_version}) to finish {} before eukhe {} replaces it.",
                    crate::daemon_work::describe(&work),
                    client.version
                ));
          told = true;
        }
        daemon_client.close();
        tokio::time::sleep(WORK_POLL_INTERVAL).await;
      }
      match reprobe(socket_path, daemon.id).await {
        Reprobe::Gone => return Ok(Handoff::Freed),
        Reprobe::Changed => return Ok(Handoff::Changed),
        Reprobe::Same(reread) => {
          if was_idle && crate::daemon_work::in_flight(&reread).await.is_empty() {
            self.drain(socket_path, &reread, takeover).await?;
            return Ok(Handoff::Freed);
          }
          again = Some(reread);
        }
      }
    }
  }

  async fn drain(
    &self,
    socket_path: &Path,
    client: &DaemonClient,
    takeover: &impl SocketTakeover,
  ) -> Result<()> {
    let _ = client.request_shutdown(/*if_idle*/ None).await;
    client.close();
    self
      .await_release(socket_path, takeover, "did not stop after its drain")
      .await
  }

  async fn await_spawned(&self, client: Build<'_>, mut supervisor: Child) -> Result<Launched> {
    let socket_path = self.socket_path.as_path();
    let deadline = Instant::now() + Duration::from_millis(DAEMON_STARTUP_TIMEOUT_MS);
    let mut startup_output = match supervisor.stderr.take() {
      Some(mut stderr) => {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
          .name("daemon-startup-stderr".to_string())
          .spawn(move || {
            let mut kept = Vec::new();
            let mut chunk = [0_u8; 4096];
            loop {
              match stderr.read(&mut chunk) {
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Ok(0) | Err(_) => break,
                Ok(read) => {
                  kept.extend_from_slice(&chunk[..read]);
                  let excess = kept.len().saturating_sub(STARTUP_OUTPUT_LIMIT);
                  kept.drain(..excess);
                }
              }
            }
            let _ = sender.send(kept);
          })
          .context("read the Eukhe daemon's startup output")?;
        Some(receiver)
      }
      None => None,
    };
    loop {
      if let Some(status) = supervisor.try_wait().ok().flatten() {
        let output = read_startup_output(startup_output.take()).await;
        return self.finish_exited(client, status, &output).await;
      }
      let probe = probe_daemon(socket_path);
      tokio::pin!(probe);
      let probed = loop {
        tokio::select! {
            result = &mut probe => break result,
            () = tokio::time::sleep(Duration::from_millis(DAEMON_PROBE_INTERVAL_MS)) => {
                if let Some(status) = supervisor.try_wait().ok().flatten() {
                    let output = read_startup_output(startup_output.take()).await;
                    return self.finish_exited(client, status, &output).await;
                }
                if Instant::now() > deadline {
                    return Err(self.startup_timed_out());
                }
            }
        }
      };
      match probed {
        DaemonProbe::Foreign(reason) => return Err(self.incompatible(&reason)),
        DaemonProbe::Absent | DaemonProbe::Unresponsive(_) => {}
        DaemonProbe::Answered {
          client: daemon_client,
          protocol,
        } => {
          if let Some(status) = supervisor.try_wait().ok().flatten() {
            daemon_client.close();
            let output = read_startup_output(startup_output.take()).await;
            return self.finish_exited(client, status, &output).await;
          }
          if let Protocol::Compatible = protocol {
            let ready = DaemonReady::using(client, daemon_client.daemon_build());
            let ours = daemon_client
              .hello()
              .get("supervisorPid")
              .and_then(serde_json::Value::as_u64)
              == Some(u64::from(supervisor.id()));
            daemon_client.close();
            return Ok(Launched {
              ready,
              spawned: ours.then_some(supervisor),
            });
          }
          daemon_client.close();
        }
      }
      if Instant::now() > deadline {
        return Err(self.startup_timed_out());
      }
    }
  }

  fn startup_timed_out(&self) -> anyhow::Error {
    anyhow!(
            "Timed out waiting for the Eukhe daemon to start on {}. Run: {}, then retry the original command.",
            self.socket_path.display(),
            self.stop_hint
        )
  }

  async fn finish_exited(
    &self,
    client: Build<'_>,
    status: std::process::ExitStatus,
    output: &str,
  ) -> Result<Launched> {
    let socket_path = self.socket_path.as_path();
    if output.contains("Daemon socket already in use") {
      let probed = tokio::time::timeout(EXITED_PROBE_TIMEOUT, probe_daemon(socket_path)).await;
      match probed {
        Ok(DaemonProbe::Answered {
          client: daemon_client,
          protocol: Protocol::Compatible,
        }) => {
          let ready = DaemonReady::using(client, daemon_client.daemon_build());
          daemon_client.close();
          return Ok(Launched {
            ready,
            spawned: None,
          });
        }
        Ok(DaemonProbe::Answered {
          client: daemon_client,
          protocol: Protocol::Incompatible,
        }) => daemon_client.close(),
        Ok(DaemonProbe::Absent | DaemonProbe::Foreign(_) | DaemonProbe::Unresponsive(_))
        | Err(_) => {}
      }
    }
    Err(exited_error(socket_path, status, output))
  }

  async fn retire_legacy_daemon(&self, client: Build<'_>, takeover: &impl SocketTakeover) {
    let legacy = eukhe_types::platform::daemon_socket::legacy_daemon_socket_path();
    if self.socket_path != eukhe_types::platform::daemon_socket::default_daemon_socket_path()
      || self.socket_path == legacy
    {
      return;
    }
    let DaemonProbe::Answered {
      client: daemon_client,
      protocol: _,
    } = probe_daemon(&legacy).await
    else {
      return;
    };
    match replacement_verdict(client, daemon_client.daemon_build(), Caller::Interactive) {
      Replacement::Replace => {
        match self
          .stop_daemon_if_idle(&legacy, &daemon_client, takeover)
          .await
        {
          Ok(IdleStop::Stopped) => {}
          Ok(IdleStop::Busy) => tracing::info!(
              socket = %legacy.display(),
              "the earlier release's daemon has active work; a later start stops it"
          ),
          Err(error) => tracing::warn!(
              socket = %legacy.display(),
              "the earlier release's daemon was not stopped: {error:#}"
          ),
        }
      }
      Replacement::Keep(_) => daemon_client.close(),
    }
  }

  fn incompatible(&self, why: &str) -> anyhow::Error {
    anyhow!(
            "An incompatible Eukhe daemon is running on {} ({why}).\n\nRun:\n  {}\n\nThen retry the original command.",
            self.socket_path.display(),
            self.stop_hint
        )
  }

  async fn stop_daemon_if_idle(
    &self,
    socket_path: &Path,
    client: &DaemonClient,
    takeover: &impl SocketTakeover,
  ) -> Result<IdleStop> {
    let answer = ask_idle_shutdown(client).await;
    client.close();
    match answer {
      IdleAnswer::NotOffered | IdleAnswer::Refused => Ok(IdleStop::Busy),
      IdleAnswer::Unanswered => {
        Ok(IdleStop::after_wait(socket_path, takeover.shutdown_wait()).await)
      }
      IdleAnswer::Agreed => {
        self
          .await_release(
            socket_path,
            takeover,
            "did not stop after it agreed to an idle shutdown",
          )
          .await?;
        Ok(IdleStop::Stopped)
      }
    }
  }

  async fn await_release(
    &self,
    socket_path: &Path,
    takeover: &impl SocketTakeover,
    what: &str,
  ) -> Result<()> {
    if !socket_released(socket_path, takeover.shutdown_wait()).await {
      takeover
        .stop_holder(
          socket_path,
          &format!("the Eukhe daemon on {} {what}", socket_path.display()),
        )
        .await?;
    }
    Ok(())
  }

  fn spawn(&self) -> Result<Child> {
    let mut command = self
      .command
      .lock()
      .map_err(|_| anyhow!("the supervisor command's lock is poisoned"))?;
    command
      .spawn()
      .with_context(|| format!("spawn the Eukhe daemon on {}", self.socket_path.display()))
  }
}

impl Launched {
  fn found(ready: DaemonReady) -> Self {
    Self {
      ready,
      spawned: None,
    }
  }
}

impl DaemonLauncher for ProcessLauncher {
  #[tracing::instrument(skip_all, fields(socket = %self.socket_path.display()))]
  async fn ensure(&self) -> Result<()> {
    if let Some(notice) = self.ensure_background(Build::THIS).await?.notice() {
      tracing::warn!("{notice}");
    }
    Ok(())
  }
}

async fn probe_daemon(socket_path: &Path) -> DaemonProbe {
  let client = match DaemonClient::connect(socket_path).await {
    Ok((client, _events)) => client,
    Err(error) => return classify_probe_failure(&error),
  };
  let hello = client.hello();
  let compatible = Wire::THIS.speaks(hello);
  DaemonProbe::Answered {
    client: Box::new(client),
    protocol: if compatible {
      Protocol::Compatible
    } else {
      Protocol::Incompatible
    },
  }
}

fn classify_probe_failure(error: &anyhow::Error) -> DaemonProbe {
  if is_foreign_daemon(error) {
    return DaemonProbe::Foreign(format!("{error:#}"));
  }
  let io_kind = error.chain().find_map(|cause| {
    cause
      .downcast_ref::<std::io::Error>()
      .map(std::io::Error::kind)
  });
  if io_kind == Some(std::io::ErrorKind::PermissionDenied) {
    return DaemonProbe::Foreign(format!("{error:#}"));
  }
  if matches!(
    io_kind,
    Some(std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused)
  ) {
    return DaemonProbe::Absent;
  }
  DaemonProbe::Unresponsive(format!("{error:#}"))
}

async fn read_startup_output(reader: Option<tokio::sync::oneshot::Receiver<Vec<u8>>>) -> String {
  let Some(reader) = reader else {
    return String::new();
  };
  match tokio::time::timeout(STARTUP_OUTPUT_WAIT, reader).await {
    Ok(Ok(bytes)) => String::from_utf8_lossy(&bytes).trim().to_owned(),
    Ok(Err(_)) | Err(_) => String::new(),
  }
}

fn exited_error(
  socket_path: &Path,
  status: std::process::ExitStatus,
  output: &str,
) -> anyhow::Error {
  if output.is_empty() {
    anyhow!(
      "The Eukhe daemon exited before it served {} ({status}) and printed no error.",
      socket_path.display()
    )
  } else {
    anyhow!(
      "The Eukhe daemon exited before it served {} ({status}): {output}",
      socket_path.display()
    )
  }
}

async fn reprobe(socket_path: &Path, daemon_id: &str) -> Reprobe {
  match probe_daemon(socket_path).await {
    DaemonProbe::Absent => Reprobe::Gone,
    DaemonProbe::Foreign(_) | DaemonProbe::Unresponsive(_) => Reprobe::Changed,
    DaemonProbe::Answered { client, .. } => {
      if client.daemon_build().id == daemon_id {
        Reprobe::Same(client)
      } else {
        client.close();
        Reprobe::Changed
      }
    }
  }
}

pub async fn socket_released(socket_path: &Path, within: Duration) -> bool {
  let deadline = Instant::now() + within;
  while Instant::now() < deadline {
    if !socket_accepts(socket_path).await {
      return true;
    }
    tokio::time::sleep(RELEASE_PROBE_INTERVAL).await;
  }
  false
}

async fn socket_accepts(socket_path: &Path) -> bool {
  let connect = eukhe_types::platform::transport::connect_transport(
    socket_path,
    eukhe_bend::rules::server_peer::PEER_RULES,
  );
  matches!(
    tokio::time::timeout(RELEASE_PROBE_TIMEOUT, connect).await,
    Ok(Ok(_))
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[tokio::test]
  async fn a_supervisor_that_exits_before_it_serves_fails_the_start_with_its_error() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("daemon.sock");
    let mut command = Command::new("sh");
    command.args([
            "-c",
            "echo 'Error: write /agent/supervisor-config.tmp-7: No space left on device (os error 28)' >&2; exit 1",
        ]);
    let launcher = ProcessLauncher::new(command, &socket, "eukhe shutdown --force");
    let started = Instant::now();
    let error = launcher.ensure_background(Build::THIS).await.unwrap_err();
    assert_eq!(
            (
                error.to_string(),
                started.elapsed() < Duration::from_millis(DAEMON_STARTUP_TIMEOUT_MS)
            ),
            (
                format!(
                    "The Eukhe daemon exited before it served {} (exit status: 1): Error: write /agent/supervisor-config.tmp-7: No space left on device (os error 28)",
                    socket.display()
                ),
                true
            )
        );
  }

  #[tokio::test]
  async fn a_supervisor_that_exits_beside_a_silent_listener_fails_with_its_error() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("daemon.sock");
    let listener = std::sync::Arc::new(std::sync::Mutex::new(None));
    let held = std::sync::Arc::clone(&listener);
    let mut command = Command::new("sh");
    command.args([
      "-c",
      "echo 'Error: the socket holder never greeted' >&2; exit 1",
    ]);
    let launcher = ProcessLauncher::new(command, &socket, "eukhe shutdown --force")
      .with_spawn_check(move |socket| {
        let bound = eukhe_types::platform::transport::bind_tokio(socket)?;
        *held.lock().expect("listener slot") = Some(bound);
        Ok(())
      });
    let started = Instant::now();
    let error = launcher.ensure_background(Build::THIS).await.unwrap_err();
    assert_eq!(
            (
                error.to_string(),
                started.elapsed() < Duration::from_secs(5)
            ),
            (
                format!(
                    "The Eukhe daemon exited before it served {} (exit status: 1): Error: the socket holder never greeted",
                    socket.display()
                ),
                true
            )
        );
  }

  #[test]
  fn probe_connect_failures_keep_foreign_absent_and_transient_distinct() {
    let denied = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
      .context("Failed to connect to the Eukhe daemon.");
    assert!(matches!(
      classify_probe_failure(&denied),
      DaemonProbe::Foreign(_)
    ));
    for kind in [
      std::io::ErrorKind::NotFound,
      std::io::ErrorKind::ConnectionRefused,
    ] {
      let absent = anyhow::Error::new(std::io::Error::from(kind))
        .context("Failed to connect to the Eukhe daemon.");
      assert!(matches!(
        classify_probe_failure(&absent),
        DaemonProbe::Absent
      ));
    }
    let foreign = anyhow::Error::new(crate::daemon_client::ForeignDaemon {
      socket_path: PathBuf::from("/tmp/daemon.sock"),
      greeting: crate::daemon_client::ForeignGreeting::Protocol("other".to_string()),
    });
    assert!(matches!(
      classify_probe_failure(&foreign),
      DaemonProbe::Foreign(_)
    ));
    let timeout = anyhow!("Timed out after 15000ms waiting for the Eukhe daemon handshake.");
    assert!(matches!(
      classify_probe_failure(&timeout),
      DaemonProbe::Unresponsive(_)
    ));
  }
}
