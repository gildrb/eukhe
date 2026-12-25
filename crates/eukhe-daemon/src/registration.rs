use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use eukhe_types::daemon::DaemonCommand;
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use crate::protocol::current_protocol_info;
use crate::worker::WorkerConfig;
use eukhe_types::platform::transport::{
  connect_transport, AsyncReadHalf, AsyncWriteHalf, TransportStream,
};

/// The supervisor's definitive rejection of a registration (`Supervisor::
/// adopt_registered_worker`'s unknown-worker error, the TS string): the
/// supervisor has no descriptor for this worker, so no daemon will ever
/// adopt or route to the process again. The registration loop treats it as
/// terminal instead of retrying forever — the worker retires (the graceful
/// self-exit `crate::supervisor_lost` documents as the refused-registration
/// self-heal) so it stops holding its session lease against every future
/// resume while staying invisible to the roster.
pub(crate) const UNKNOWN_SESSION_WORKER_PREFIX: &str = "Unknown session worker";

/// Whether a registration failure is the definitive unknown-worker
/// rejection (no supervisor owns this identity) rather than a transient
/// one (a shut-down supervisor, an unreachable socket) the loop must
/// outlive with backoff.
fn is_definitive_rejection(message: &str) -> bool {
  message.contains(UNKNOWN_SESSION_WORKER_PREFIX)
}

/// The supervisor's refusal for a worker registering into its own
/// unfinished stop: it carries the definitive unknown-worker prefix, so the
/// registrant retires instead of re-registering into the same stop.
pub(crate) fn tombstoned_registration_refusal(active_session_id: &str) -> String {
  format!(
        "{UNKNOWN_SESSION_WORKER_PREFIX}: {active_session_id} is stopping: the stop was forwarded; registration refused"
    )
}

/// Backoff between failed registration attempts, mirroring the supervisor's
/// worker-restart backoff: 250ms base, doubling, capped at 30s. Resets after
/// one successful registration.
const BASE_BACKOFF_MS: u64 = 250;
const MAX_BACKOFF_MS: u64 = 30_000;
const CONNECT_TIMEOUT_MS: u64 = 1_000;
const RESPONSE_TIMEOUT_MS: u64 = 10_000;

/// Runtime signals into the registration loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistrationSignal {
  /// The worker's session was created; re-register so the supervisor's
  /// roster entry carries the persisted session id.
  SessionCreated { session_id: String },
}

/// Handle for the worker runtime to notify the registration loop.
#[derive(Clone)]
pub struct RegistrationHandle {
  session_id: Arc<std::sync::Mutex<Option<String>>>,
  tx: mpsc::UnboundedSender<RegistrationSignal>,
  /// Set when the supervisor definitively rejected this worker's
  /// identity: the worker runtime watches it to retire (the graceful
  /// self-exit releasing the session lease) instead of serving on with
  /// no daemon able to reach it.
  retired: Arc<tokio::sync::Notify>,
}

impl RegistrationHandle {
  /// Record the persisted session id and trigger a re-registration.
  ///
  /// # Panics
  ///
  /// Panics when the session-id mutex is poisoned (a holder panicked
  /// while holding the lock).
  pub fn notify_session_created(&self, session_id: String) {
    *self.session_id.lock().unwrap() = Some(session_id.clone());
    let _ = self
      .tx
      .send(RegistrationSignal::SessionCreated { session_id });
  }

  /// Resolve once the supervisor definitively rejected this worker's
  /// identity (the unknown-worker verdict): no supervisor can ever adopt
  /// or route to this process again, so the worker must retire.
  pub async fn retired(&self) {
    self.retired.notified().await;
  }
}

/// The registration identity a worker presents: its supervisor-issued
/// bootstrap identity (active session id, token) plus where its own socket
/// lives. Stable across supervisor restarts.
#[derive(Debug, Clone)]
struct Identity {
  active_session_id: String,
  socket_path: String,
  worker_instance_id: String,
  token: String,
}

/// Start the registration loop for a worker spawned under a supervisor.
/// Returns `None` when the worker has no supervisor socket (a standalone
/// worker run directly by a test or user); such a worker has nobody to
/// register with.
#[must_use]
pub fn start(config: &WorkerConfig) -> Option<RegistrationHandle> {
  if config.supervisor_socket_path.as_os_str().is_empty() {
    return None;
  }
  let identity = Identity {
    active_session_id: config.active_session_id.clone(),
    socket_path: config.socket_path.to_string_lossy().to_string(),
    worker_instance_id: config.worker_instance_id.clone(),
    token: config.token.clone(),
  };
  let session_id = Arc::new(std::sync::Mutex::new(None));
  let retired = Arc::new(tokio::sync::Notify::new());
  let (tx, rx) = mpsc::unbounded_channel();
  let task = RegistrationTask {
    supervisor_socket_path: PathBuf::from(&config.supervisor_socket_path),
    identity,
    session_id: Arc::clone(&session_id),
    retired: Arc::clone(&retired),
    signals: rx,
  };
  tokio::spawn(async move {
    task.run().await;
  });
  Some(RegistrationHandle {
    session_id,
    tx,
    retired,
  })
}

struct RegistrationTask {
  supervisor_socket_path: PathBuf,
  identity: Identity,
  session_id: Arc<std::sync::Mutex<Option<String>>>,
  /// Shared with the handle: set once the supervisor's rejection of this
  /// identity is definitive, so the worker runtime can retire.
  retired: Arc<tokio::sync::Notify>,
  signals: mpsc::UnboundedReceiver<RegistrationSignal>,
}

fn current_session_id(session_id: &Arc<std::sync::Mutex<Option<String>>>) -> Option<String> {
  session_id.lock().unwrap().clone()
}

impl RegistrationTask {
  /// Register, hold the connection open as the liveness watch, and repeat
  /// with backoff for as long as the worker lives. The one terminal exit:
  /// the supervisor's definitive unknown-worker rejection — on the initial
  /// registration or the in-place `SessionCreated` re-registration — its
  /// descriptor for this identity is gone, so no daemon will ever adopt
  /// the process again, and a worker that kept retrying would hold its
  /// session lease forever while staying invisible to every roster (the
  /// refused-registration self-heal retires it instead).
  async fn run(mut self) {
    let mut backoff = BASE_BACKOFF_MS;
    loop {
      let attempt = self.connect_and_register().await;
      match attempt {
        Ok((reader, writer)) => {
          backoff = BASE_BACKOFF_MS;
          if let Err(error) = self.hold_connection(reader, writer).await {
            let message = format!("{error:#}");
            if self.retire_if_rejected(&message) {
              return;
            }
            debug_log(&format!("registration connection lost: {message}"));
          }
          // Immediately retry: the supervisor may just have closed
          // for a restart, and the first reconnect is cheap.
        }
        Err(error) => {
          let message = format!("{error:#}");
          if self.retire_if_rejected(&message) {
            return;
          }
          debug_log(&format!(
            "registration failed: {message}; retrying in {backoff}ms"
          ));
        }
      }
      tokio::time::sleep(Duration::from_millis(backoff)).await;
      backoff = (backoff * 2).min(MAX_BACKOFF_MS);
    }
  }

  fn retire_if_rejected(&self, message: &str) -> bool {
    if !is_definitive_rejection(message) {
      return false;
    }

    debug_log(&format!(
      "registration refused for good: {message}; retiring"
    ));
    self.retired.notify_one();
    true
  }

  /// Connect to the supervisor, consume its hello, and send one
  /// `worker_register` envelope. Returns the open connection on success.
  async fn connect_and_register(
    &self,
  ) -> Result<(BufReader<Box<dyn AsyncReadHalf>>, Box<dyn AsyncWriteHalf>)> {
    let connect = connect_transport(
      &self.supervisor_socket_path,
      eukhe_bend::rules::server_peer::PEER_RULES,
    );
    let stream = tokio::time::timeout(Duration::from_millis(CONNECT_TIMEOUT_MS), connect)
      .await
      .map_err(|_| anyhow!("registration connect timed out"))??;
    let stream: Box<dyn TransportStream> = stream;
    let (read_half, mut write_half) = stream.split();
    let mut reader = BufReader::new(read_half);
    // The supervisor writes daemon_hello before reading any command.
    let hello = read_line(&mut reader).await.context("read daemon hello")?;
    if hello.get("type").and_then(Value::as_str) != Some("daemon_hello") {
      bail!("unexpected first line from supervisor");
    }
    let session_id = current_session_id(&self.session_id);
    self
      .send_register(&mut reader, &mut write_half, session_id.as_deref())
      .await?;
    Ok((reader, write_half))
  }

  /// Send one registration envelope and await its response.
  async fn send_register(
    &self,
    reader: &mut BufReader<Box<dyn AsyncReadHalf>>,
    writer: &mut Box<dyn AsyncWriteHalf>,
    session_id: Option<&str>,
  ) -> Result<()> {
    let request_id = uuid::Uuid::new_v4().to_string();
    let command = DaemonCommand::WorkerRegister {
      id: Some(request_id.clone()),
      active_session_id: self.identity.active_session_id.clone(),
      session_id: session_id.map(str::to_string),
      socket_path: self.identity.socket_path.clone(),
      worker_instance_id: self.identity.worker_instance_id.clone(),
      token: self.identity.token.clone(),
      pid: u64::from(std::process::id()),
      build_id: Some(eukhe_build_info::DAEMON_BUILD_ID.to_string()),
      rest: Map::default(),
    };
    let envelope = json!({
        "type": "command",
        "id": request_id,
        "protocol": current_protocol_info(),
        "command": command,
    });
    let mut line = serde_json::to_string(&envelope)?;
    line.push('\n');
    writer
      .write_all(line.as_bytes())
      .await
      .context("write registration")?;
    writer.flush().await?;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(RESPONSE_TIMEOUT_MS);
    loop {
      let response = tokio::time::timeout_at(deadline, read_line(reader)).await;
      let response = if let Ok(response) = response {
        response?
      } else {
        bail!("registration response timed out")
      };
      if response.get("id").and_then(Value::as_str) != Some(request_id.as_str()) {
        // A broadcast line; keep reading for our response.
        continue;
      }
      if response.get("success").and_then(Value::as_bool) != Some(true) {
        bail!(
          "registration rejected: {}",
          response
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown error")
        );
      }
      return Ok(());
    }
  }

  /// Hold the registration connection open as the liveness watch: the
  /// connection's death is what triggers re-registration. Ends when the
  /// supervisor closes the socket or the runtime signals a session-id
  /// update (re-registered in place on the same connection).
  async fn hold_connection(
    &mut self,
    mut reader: BufReader<Box<dyn AsyncReadHalf>>,
    mut writer: Box<dyn AsyncWriteHalf>,
  ) -> Result<()> {
    loop {
      let mut watch_line = String::new();
      let read = reader.read_line(&mut watch_line);
      tokio::select! {
          read = read => match read {
              Ok(0) => bail!("supervisor closed the registration connection"),
              Ok(_) => {
                  // Broadcast lines (daemon_closing, session events);
                  // registration only watches for connection death.
              }
              Err(error) => bail!("registration connection error: {error}"),
          },
          signal = self.signals.recv() => match signal {
              None => {
                  // The worker runtime went away; nothing to watch for.
                  return Ok(());
              }
              Some(RegistrationSignal::SessionCreated { session_id }) => {
                  *self.session_id.lock().unwrap() = Some(session_id);
                  let session_id = current_session_id(&self.session_id);
                  self.send_register(&mut reader, &mut writer, session_id.as_deref())
                      .await?;
              }
          },
      }
    }
  }
}

/// Read one JSONL line from the supervisor connection.
async fn read_line(reader: &mut BufReader<Box<dyn AsyncReadHalf>>) -> Result<Value> {
  let mut line = String::new();
  let read = reader.read_line(&mut line).await?;
  if read == 0 {
    bail!("connection closed by supervisor");
  }
  let trimmed = line.trim();
  if trimmed.is_empty() {
    bail!("empty line from supervisor");
  }
  serde_json::from_str(trimmed).context("invalid supervisor line")
}

fn debug_log(message: &str) {
  if std::env::var("EUKHE_DAEMON_DEBUG").is_ok() {
    eprintln!("[worker {} registration] {message}", std::process::id());
  }
}

#[cfg(test)]
#[path = "registration_tests.rs"]
mod tests;
