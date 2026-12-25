use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use eukhe_types::platform::transport::{connect_transport, AsyncReadHalf, AsyncWriteHalf};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::protocol::{current_protocol_info, DaemonResponse};

/// Sentinel for command-level timeouts.
#[derive(Debug, thiserror::Error)]
#[error("supervisor link request timed out")]
struct LinkTimeout;

/// Marker for write-phase failures: the command never reached the
/// supervisor, so a transparent reconnect-and-retry is safe. The TS link
/// gets the same property from its close listener (teardown before the
/// next request reconnects); this link discovers death lazily instead.
#[derive(Debug, thiserror::Error)]
#[error("supervisor link write failed before the request was sent")]
struct LinkWriteFailed;

/// A connect that never reached a supervisor (nothing listens on the
/// socket: the supervisor is down or restarting): no command was sent, so
/// a retry once the supervisor accepts again is safe.
#[derive(Debug, thiserror::Error)]
#[error("connect supervisor {socket}")]
struct LinkConnectFailed {
  socket: String,
  #[source]
  source: Box<dyn std::error::Error + Send + Sync>,
}

/// Whether `error` is a link connect that reached no supervisor (see
/// [`LinkConnectFailed`]): no command was sent.
#[must_use]
pub(crate) fn supervisor_unreachable(error: &anyhow::Error) -> bool {
  error.downcast_ref::<LinkConnectFailed>().is_some()
}

/// One request/response exchange over the supervisor client socket.
struct LinkClient {
  reader: BufReader<Box<dyn AsyncReadHalf>>,
  writer: Box<dyn AsyncWriteHalf>,
  next_id: u64,
}

impl LinkClient {
  /// Send one command envelope and read the line that answers its id.
  /// Broadcast lines on the client socket are skipped; ids keep them
  /// apart from the response this request waits for. A write failure is
  /// tagged [`LinkWriteFailed`] (the command was not sent); everything
  /// after the write is uncertain and surfaces as a plain error.
  async fn request(&mut self, command: Value, timeout: Duration) -> Result<DaemonResponse> {
    let deadline = tokio::time::Instant::now() + timeout;
    self.exchange(command, Some(deadline), &mut |_| {}).await
  }

  /// [`Self::request`] with an optional deadline, handing every other
  /// line the socket carries before the response to `on_frame` (a held
  /// request's progress frames).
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

  /// Write one command envelope; returns its id. A write failure is
  /// tagged [`LinkWriteFailed`] (the command was not sent).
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

/// A supervisor connection kept open after its response: the supervisor
/// holds what the request acquired (a provider admission slot, a headless
/// parent registration) until the connection closes, so dropping this —
/// or the process dying — releases it.
pub(crate) struct HeldLink {
  client: LinkClient,
}

impl HeldLink {
  /// Wait until the supervisor sends a `frame_type` frame on this
  /// connection, or closes it.
  ///
  /// # Errors
  ///
  /// Returns an error when the connection cannot be read or carries a
  /// line that is not JSON.
  #[tracing::instrument(level = "debug", skip(self))]
  pub(crate) async fn until_frame(&mut self, frame_type: &str) -> Result<()> {
    while let Some(frame) = self.next_frame().await? {
      if frame.get("type").and_then(Value::as_str) == Some(frame_type) {
        return Ok(());
      }
    }
    Ok(())
  }

  /// The next frame the supervisor sends on this connection; `None` once
  /// it closes the connection.
  ///
  /// # Errors
  ///
  /// Returns an error when the connection cannot be read or carries a
  /// line that is not JSON.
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

  /// Send one more command on this connection without waiting for its
  /// answer: the answer arrives as a later frame ([`Self::next_frame`]).
  ///
  /// # Errors
  ///
  /// Returns an error when the command cannot be written.
  #[tracing::instrument(level = "trace", skip_all)]
  pub(crate) async fn send(&mut self, command: Value) -> Result<()> {
    self.client.write(command).await.map(drop)
  }
}

/// Supervisor connection endpoint for a daemon worker. Each request uses its
/// own socket so a long-poll or slow worker cannot block a roster or message
/// admission request behind the connection's read lock.
pub struct SupervisorLink {
  socket_path: PathBuf,
}

impl SupervisorLink {
  #[must_use]
  pub fn new(socket_path: PathBuf) -> Self {
    Self { socket_path }
  }

  /// The supervisor socket this link dials.
  #[must_use]
  pub fn socket_path(&self) -> &Path {
    &self.socket_path
  }

  /// Send one request over an independent connection. Once a command is
  /// written it is never retried; only a failed write can reconnect once.
  ///
  /// # Errors
  ///
  /// Returns an error when the connect fails, the deadline passes
  /// before the response lands (a link timeout), or the command write
  /// or response read fails (a failed write reconnects once, then
  /// errors).
  pub async fn request(&self, command: Value, timeout: Duration) -> Result<DaemonResponse> {
    // Include connect and the supervisor hello in the caller's deadline:
    // a socket that accepts but never greets must not stall this request.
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

  /// Send one request whose effect lasts as long as its connection (a
  /// provider admission slot): no deadline after the connect (the answer
  /// may wait for a free slot), every non-response line before the
  /// answer goes to `on_frame`, and the connection comes back with the
  /// response so the caller decides when it closes. A failed write
  /// reconnects once, like [`Self::request`].
  ///
  /// # Errors
  ///
  /// Returns an error when the connect or the hello does not finish
  /// within `connect_timeout`, or the command write or the response
  /// read fails.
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

  /// Consume the supervisor hello and hand back a live client.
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

  /// Send a request and require a successful response; returns its data.
  ///
  /// # Errors
  ///
  /// Returns an error when the underlying request fails, or the
  /// response reports failure (its error text, or "request failed"
  /// when it carries none).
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
