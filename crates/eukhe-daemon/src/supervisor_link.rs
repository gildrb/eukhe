use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use eukhe_types::platform::transport::{connect_transport, AsyncReadHalf, AsyncWriteHalf};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::protocol::{current_protocol_info, DaemonResponse};

#[derive(Debug, thiserror::Error)]
#[error("supervisor link request timed out")]
struct LinkTimeout;

#[derive(Debug, thiserror::Error)]
#[error("supervisor link write failed before the request was sent")]
struct LinkWriteFailed;

#[derive(Debug, thiserror::Error)]
#[error("connect supervisor {socket}")]
struct LinkConnectFailed {
  socket: String,
  #[source]
  source: Box<dyn std::error::Error + Send + Sync>,
}

#[must_use]
pub(crate) fn supervisor_unreachable(error: &anyhow::Error) -> bool {
  error.downcast_ref::<LinkConnectFailed>().is_some()
}

struct LinkClient {
  reader: BufReader<Box<dyn AsyncReadHalf>>,
  writer: Box<dyn AsyncWriteHalf>,
  next_id: u64,
}

impl LinkClient {
  async fn request(&mut self, command: Value, timeout: Duration) -> Result<DaemonResponse> {
    let deadline = tokio::time::Instant::now() + timeout;
    self.exchange(command, Some(deadline), &mut |_| {}).await
  }

  async fn exchange(
    &mut self,
    command: Value,
    deadline: Option<tokio::time::Instant>,
    on_frame: &mut (dyn FnMut(&Value) + Send),
  ) -> Result<DaemonResponse> {
    let id = self.write(command).await?;
    loop {
      let mut line = String::new();
      let read = if let Some(deadline) = deadline {
        tokio::time::timeout_at(deadline, self.reader.read_line(&mut line))
          .await
          .map_err(|_| LinkTimeout)?
      } else {
        self.reader.read_line(&mut line).await
      }
      .context("supervisor link closed")?;
      if read == 0 {
        return Err(anyhow!("supervisor link closed"));
      }
      if line.trim().is_empty() {
        continue;
      }
      let value: Value = serde_json::from_str(line.trim())
        .with_context(|| format!("invalid link response: {line}"))?;
      if value.get("id").and_then(Value::as_str) == Some(id.as_str()) {
        return serde_json::from_value(value)
          .map_err(|error| anyhow!("invalid link response: {error}"));
      }
      on_frame(&value);
    }
  }

  async fn write(&mut self, command: Value) -> Result<String> {
    let id = format!("link-{}", self.next_id);
    self.next_id += 1;
    let envelope = json!({
        "type": "command",
        "id": id,
        "protocol": current_protocol_info(),
        "command": command,
    });
    let mut line = serde_json::to_string(&envelope).context("serialize link command")?;
    line.push('\n');
    self
      .writer
      .write_all(line.as_bytes())
      .await
      .map_err(|error| anyhow::Error::new(LinkWriteFailed).context(error))?;
    self
      .writer
      .flush()
      .await
      .map_err(|error| anyhow::Error::new(LinkWriteFailed).context(error))?;
    Ok(id)
  }
}

pub(crate) struct HeldLink {
  client: LinkClient,
}

impl HeldLink {
  /// # Errors
  #[tracing::instrument(level = "debug", skip(self))]
  pub(crate) async fn until_frame(&mut self, frame_type: &str) -> Result<()> {
    while let Some(frame) = self.next_frame().await? {
      if frame.get("type").and_then(Value::as_str) == Some(frame_type) {
        return Ok(());
      }
    }
    Ok(())
  }

  /// # Errors
  #[tracing::instrument(level = "trace", skip(self))]
  pub(crate) async fn next_frame(&mut self) -> Result<Option<Value>> {
    let mut line = String::new();
    loop {
      line.clear();
      let read = self
        .client
        .reader
        .read_line(&mut line)
        .await
        .context("read the held supervisor connection")?;
      if read == 0 {
        return Ok(None);
      }
      if line.trim().is_empty() {
        continue;
      }
      return serde_json::from_str(line.trim())
        .map(Some)
        .with_context(|| format!("invalid held link frame: {line}"));
    }
  }

  /// # Errors
  #[tracing::instrument(level = "trace", skip_all)]
  pub(crate) async fn send(&mut self, command: Value) -> Result<()> {
    self.client.write(command).await.map(drop)
  }
}

pub struct SupervisorLink {
  socket_path: PathBuf,
}

impl SupervisorLink {
  #[must_use]
  pub fn new(socket_path: PathBuf) -> Self {
    Self { socket_path }
  }

  #[must_use]
  pub fn socket_path(&self) -> &Path {
    &self.socket_path
  }

  /// # Errors
  pub async fn request(&self, command: Value, timeout: Duration) -> Result<DaemonResponse> {
    let deadline = tokio::time::Instant::now() + timeout;
    tokio::time::timeout_at(deadline, async {
      let mut client = self.connect().await?;
      match client.request(command.clone(), timeout).await {
        Err(error) if error.downcast_ref::<LinkWriteFailed>().is_some() => {
          self.connect().await?.request(command, timeout).await
        }
        outcome => outcome,
      }
    })
    .await
    .map_err(|_| LinkTimeout)?
  }

  /// # Errors
  pub(crate) async fn hold(
    &self,
    command: Value,
    connect_timeout: Duration,
    mut on_frame: impl FnMut(&Value) + Send,
  ) -> Result<(DaemonResponse, HeldLink)> {
    let connect = || async {
      tokio::time::timeout(connect_timeout, self.connect())
        .await
        .map_err(|_| LinkTimeout)?
    };
    let mut client = connect().await?;
    let response = match client.exchange(command.clone(), None, &mut on_frame).await {
      Err(error) if error.downcast_ref::<LinkWriteFailed>().is_some() => {
        client = connect().await?;
        client.exchange(command, None, &mut on_frame).await?
      }
      outcome => outcome?,
    };
    Ok((response, HeldLink { client }))
  }

  async fn connect(&self) -> Result<LinkClient> {
    let stream = connect_transport(
      &self.socket_path,
      eukhe_bend::rules::server_peer::PEER_RULES,
    )
    .await
    .map_err(|error| LinkConnectFailed {
      socket: self.socket_path.display().to_string(),
      source: error.into(),
    })?;
    let (reader, writer) = stream.split();
    let mut client = LinkClient {
      reader: BufReader::new(reader),
      writer,
      next_id: 0,
    };
    let mut line = String::new();
    client
      .reader
      .read_line(&mut line)
      .await
      .context("read supervisor hello")?;
    let hello: Value = serde_json::from_str(line.trim())
      .with_context(|| format!("invalid supervisor hello: {line}"))?;
    if hello.get("type").and_then(Value::as_str) != Some("daemon_hello") {
      return Err(anyhow!("supervisor link handshake failed"));
    }
    Ok(client)
  }

  /// # Errors
  pub async fn request_success(&self, command: Value, timeout: Duration) -> Result<Value> {
    let response = self.request(command, timeout).await?;
    if !response.success {
      return Err(anyhow!(
        "{}",
        response
          .error
          .unwrap_or_else(|| "request failed".to_string())
      ));
    }
    Ok(response.data.unwrap_or(Value::Null))
  }
}

#[cfg(test)]
#[path = "supervisor_link_tests.rs"]
mod tests;
