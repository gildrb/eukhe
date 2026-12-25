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

pub(crate) const UNKNOWN_SESSION_WORKER_PREFIX: &str = "Unknown session worker";

fn is_definitive_rejection(message: &str) -> bool {
  message.contains(UNKNOWN_SESSION_WORKER_PREFIX)
}

pub(crate) fn tombstoned_registration_refusal(active_session_id: &str) -> String {
  format!(
        "{UNKNOWN_SESSION_WORKER_PREFIX}: {active_session_id} is stopping: the stop was forwarded; registration refused"
    )
}

const BASE_BACKOFF_MS: u64 = 250;
const MAX_BACKOFF_MS: u64 = 30_000;
const CONNECT_TIMEOUT_MS: u64 = 1_000;
const RESPONSE_TIMEOUT_MS: u64 = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistrationSignal {
  SessionCreated { session_id: String },
}

#[derive(Clone)]
pub struct RegistrationHandle {
  session_id: Arc<std::sync::Mutex<Option<String>>>,
  tx: mpsc::UnboundedSender<RegistrationSignal>,
  retired: Arc<tokio::sync::Notify>,
}

impl RegistrationHandle {
  /// # Panics
  pub fn notify_session_created(&self, session_id: String) {
    *self.session_id.lock().unwrap() = Some(session_id.clone());
    let _ = self
      .tx
      .send(RegistrationSignal::SessionCreated { session_id });
  }

  pub async fn retired(&self) {
    self.retired.notified().await;
  }
}

#[derive(Debug, Clone)]
struct Identity {
  active_session_id: String,
  socket_path: String,
  worker_instance_id: String,
  token: String,
}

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
  retired: Arc<tokio::sync::Notify>,
  signals: mpsc::UnboundedReceiver<RegistrationSignal>,
}

fn current_session_id(session_id: &Arc<std::sync::Mutex<Option<String>>>) -> Option<String> {
  session_id.lock().unwrap().clone()
}

impl RegistrationTask {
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
              }
              Err(error) => bail!("registration connection error: {error}"),
          },
          signal = self.signals.recv() => match signal {
              None => {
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
