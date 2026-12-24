use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use eukhe_types::daemon::{framing, DaemonPeerCommand, DaemonPeerTransportTicket};
use eukhe_types::platform::transport::connect_transport;
use serde_json::{json, Map, Value};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::daemon_client::{
  client_event_from_json, ConnectionLifetime, DaemonClientEvent, Shared, DIRECT_REQUEST_PREFIX,
  HELLO_TIMEOUT_MS,
};

const CONNECT_TIMEOUT_MS: u64 = 1_000;
pub(crate) const TICKET_TIMEOUT_MS: u64 = 5_000;
pub(crate) const DIRECT_PEER_TRANSPORT_CAPABILITY: &str = "direct_peer_transport";

#[derive(Debug)]
pub(crate) struct DirectLink {
  pub(crate) active_session_id: String,
  pub(crate) socket_path: String,
  pub(crate) connection: Arc<ConnectionLifetime>,
  writer: mpsc::UnboundedSender<Vec<u8>>,
  alive: Arc<AtomicBool>,
}

impl DirectLink {
  pub(crate) fn is_alive(&self) -> bool {
    !self.connection.is_closed() && !self.writer.is_closed()
  }

  pub(crate) fn send(&self, frame: Vec<u8>) -> bool {
    self.is_alive() && self.writer.send(frame).is_ok()
  }

  pub(crate) fn close(&self) {
    self.alive.store(false, Ordering::SeqCst);
    self.connection.close();
  }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct FrameHeader<'a> {
  #[serde(default)]
  outbound_type: Option<OutboundType>,
  #[serde(default, borrow)]
  request_id: Option<&'a str>,
}

impl<'a> FrameHeader<'a> {
  fn of(header: &'a Value) -> Option<Self> {
    serde::Deserialize::deserialize(header).ok()
  }
}

#[derive(serde::Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum OutboundType {
  DaemonHello,
  Response,
  #[serde(other)]
  Other,
}

#[derive(Default)]
pub(crate) struct DirectState {
  event_tx: std::sync::Mutex<Option<mpsc::UnboundedSender<DaemonClientEvent>>>,
  link: std::sync::Mutex<Option<Arc<DirectLink>>>,
}

impl DirectState {
  pub(crate) fn new(event_tx: mpsc::UnboundedSender<DaemonClientEvent>) -> Self {
    DirectState {
      event_tx: std::sync::Mutex::new(Some(event_tx)),
      link: std::sync::Mutex::new(None),
    }
  }

  pub(crate) fn live_link(&self) -> Option<Arc<DirectLink>> {
    self
      .link
      .lock()
      .unwrap()
      .as_ref()
      .filter(|link| link.is_alive())
      .cloned()
  }

  pub(crate) fn set_link(&self, link: Option<DirectLink>) -> bool {
    let event_tx = self.event_tx.lock().unwrap();
    let mut current = self.link.lock().unwrap();
    if let Some(previous) = current.take() {
      previous.close();
    }
    let Some(link) = link else {
      return false;
    };
    if event_tx.is_some() {
      *current = Some(Arc::new(link));
      true
    } else {
      link.close();
      false
    }
  }

  pub(crate) fn drop_link(&self, link: &Arc<DirectLink>) {
    let mut current = self.link.lock().unwrap();
    if current
      .as_ref()
      .is_some_and(|current| Arc::ptr_eq(current, link))
    {
      link.close();
      *current = None;
    }
  }

  pub(crate) fn event_sender(&self) -> Option<mpsc::UnboundedSender<DaemonClientEvent>> {
    self.event_tx.lock().unwrap().clone()
  }

  pub(crate) fn take_event_sender(&self) {
    self.event_tx.lock().unwrap().take();
  }
}

pub(crate) fn command_frame(
  request_id: &str,
  command_type: &str,
  payload: &[u8],
) -> Result<Vec<u8>> {
  framing::encode_private_frame(
    &json!({
        "kind": "command",
        "requestId": request_id,
        "commandType": command_type,
    }),
    payload,
    framing::DEFAULT_PRIVATE_FRAME_LIMITS,
  )
}

pub(crate) fn read_session_transport_ticket(
  data: &Value,
  active_session_id: &str,
) -> Result<DaemonPeerTransportTicket> {
  let ticket = <DaemonPeerTransportTicket as serde::Deserialize>::deserialize(data)
    .context("invalid direct transport ticket")?;
  if ticket.purpose != "session_client"
    || [
      &ticket.socket_path,
      &ticket.worker_instance_id,
      &ticket.active_session_id,
      &ticket.grant_id,
      &ticket.token,
      &ticket.expires_at,
    ]
    .iter()
    .any(|field| field.is_empty())
  {
    bail!("incomplete direct transport ticket");
  }
  if ticket.active_session_id != active_session_id {
    bail!("direct transport ticket names another session");
  }
  let expires = iso_to_unix_ms(&ticket.expires_at).unwrap_or(0);
  if expires <= unix_now_ms() {
    bail!("direct transport ticket expired");
  }
  let Some(current) = eukhe_types::platform::socket_identity(Path::new(&ticket.socket_path)) else {
    bail!("direct transport socket is gone");
  };
  if current != ticket.socket_identity {
    bail!("direct transport socket identity changed");
  }
  Ok(ticket)
}

// One handshake in order (connect, hello, peer_auth, pumps); splitting it
// would scatter the single flow.
#[allow(clippy::too_many_lines)]
pub(crate) async fn connect_direct(
  ticket: DaemonPeerTransportTicket,
  shared: Arc<Shared>,
  event_tx: mpsc::UnboundedSender<DaemonClientEvent>,
) -> Result<DirectLink> {
  let stream = timeout(
    Duration::from_millis(CONNECT_TIMEOUT_MS),
    connect_transport(
      Path::new(&ticket.socket_path),
      eukhe_bend::rules::server_peer::PEER_RULES,
    ),
  )
  .await
  .map_err(|_| anyhow!("timed out connecting to the session worker socket"))?
  .context("failed to connect to the session worker socket")?;
  let (reader, writer) = stream.split();

  let mut reader = framing::PrivateFrameReader::new(reader, framing::DEFAULT_PRIVATE_FRAME_LIMITS);
  let mut writer = writer;
  let hello = timeout(Duration::from_millis(HELLO_TIMEOUT_MS), reader.read_frame())
    .await
    .map_err(|_| anyhow!("timed out waiting for the session worker hello"))?
    .context("session worker closed before its hello")?
    .ok_or_else(|| anyhow!("session worker closed before its hello"))?;
  if !matches!(
    FrameHeader::of(&hello.header),
    Some(FrameHeader {
      outbound_type: Some(OutboundType::DaemonHello),
      ..
    })
  ) {
    bail!("unexpected first frame from the session worker");
  }

  let DaemonPeerTransportTicket {
    grant_id,
    token,
    worker_instance_id,
    purpose,
    active_session_id,
    socket_path,
    ..
  } = ticket;
  let request_id = format!("direct_peer_{grant_id}");
  let presentation = DaemonPeerCommand::PeerAuth {
    id: Some(request_id.clone()),
    grant_id,
    token,
    worker_instance_id,
    purpose,
    rest: Map::default(),
  };
  let frame = command_frame(
    &request_id,
    "peer_auth",
    &serde_json::to_vec(&presentation)?,
  )?;
  writer
    .write_all(&frame)
    .await
    .context("failed to send peer_auth")?;
  writer.flush().await?;

  let admitted = timeout(
    Duration::from_millis(HELLO_TIMEOUT_MS),
    read_peer_auth_response(&mut reader, &request_id),
  )
  .await
  .map_err(|_| anyhow!("timed out waiting for the peer_auth response"))??;
  if admitted != active_session_id {
    bail!("peer_auth admitted the wrong session");
  }

  let request_prefix = format!(
    "{DIRECT_REQUEST_PREFIX}{}_",
    shared.next_direct_link.fetch_add(1, Ordering::SeqCst) + 1
  );
  let connection = Arc::new(ConnectionLifetime::new(
    Arc::clone(&shared),
    request_prefix,
    "the session connection closed",
  ));
  let alive = Arc::new(AtomicBool::new(true));
  let writer_connection = Arc::clone(&connection);
  let (frame_tx, mut frame_rx) = mpsc::unbounded_channel::<Vec<u8>>();
  tokio::spawn(async move {
    tokio::select! {
      biased;
      () = writer_connection.closed() => {}
      () = async {
        while let Some(frame) = frame_rx.recv().await {
          if writer.write_all(&frame).await.is_err() || writer.flush().await.is_err() {
            break;
          }
        }
      } => {}
    }
    writer_connection.close();
    let _ = writer.shutdown().await;
  });
  {
    let shared = Arc::clone(&shared);
    let event_tx = event_tx.clone();
    let alive = Arc::clone(&alive);
    let active_session_id = active_session_id.clone();
    let connection = Arc::clone(&connection);
    tokio::spawn(async move {
      tokio::select! {
        biased;
        () = connection.closed() => {}
        () = async {
      while let Ok(Some(frame)) = reader.read_frame().await {
        if let Some(FrameHeader {
          outbound_type: Some(OutboundType::Response),
          request_id,
        }) = FrameHeader::of(&frame.header)
        {
          shared.resolve(request_id.unwrap_or_default(), &frame.payload);
        } else if let Some(event) = client_event_from_json(&frame.payload) {
          let _ = event_tx.send(event);
        }
      }
        } => {}
      }
      connection.close();
      if alive.swap(false, Ordering::SeqCst) {
        let _ = event_tx.send(DaemonClientEvent::DirectLinkLost { active_session_id });
      }
    });
  }
  Ok(DirectLink {
    active_session_id,
    socket_path,
    connection,
    writer: frame_tx,
    alive,
  })
}

async fn read_peer_auth_response<R: tokio::io::AsyncRead + Unpin>(
  reader: &mut framing::PrivateFrameReader<R>,
  request_id: &str,
) -> Result<String> {
  loop {
    let Some(frame) = reader
      .read_frame()
      .await
      .context("session worker closed during peer_auth")?
    else {
      bail!("session worker closed during peer_auth");
    };
    if !matches!(
        FrameHeader::of(&frame.header),
        Some(FrameHeader {
            outbound_type: Some(OutboundType::Response),
            request_id: Some(id),
        }) if id == request_id
    ) {
      continue;
    }
    let response: eukhe_types::daemon::DaemonResponse = serde_json::from_slice(&frame.payload)?;
    if !response.success {
      bail!(
        "peer authentication failed: {}",
        response
          .error
          .unwrap_or_else(|| "unknown error".to_string())
      );
    }
    let data = response.data.unwrap_or(Value::Null);
    return Ok(
      data
        .get("activeSessionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string(),
    );
  }
}

// Milliseconds since 1970 fit `u64` for the next 500 million years.
#[allow(clippy::cast_possible_truncation)]
fn unix_now_ms() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |duration| duration.as_millis() as u64)
}

fn iso_to_unix_ms(iso: &str) -> Option<u64> {
  if iso.as_bytes().get(10) != Some(&b'T') {
    return None;
  }
  u64::try_from(eukhe_types::calendar::utc_prefix_ms(iso)?).ok()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn ticket_json(expires_at: &str) -> (serde_json::Value, tempfile::TempDir) {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("worker.sock");
    std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let identity = eukhe_types::platform::socket_identity(&socket).unwrap();
    let ticket = json!({
        "purpose": "session_client",
        "socketPath": socket.to_string_lossy(),
        "socketIdentity": { "dev": identity.dev, "ino": identity.ino },
        "workerInstanceId": "inst-1",
        "activeSessionId": "abc123",
        "grantId": "g1",
        "token": "t",
        "expiresAt": expires_at,
    });
    (ticket, dir)
  }

  async fn spawn_mock_worker(listener: tokio::net::UnixListener) {
    let (stream, _) = listener.accept().await.expect("accept");
    let (reader, mut writer) = stream.into_split();
    let mut reader =
      framing::PrivateFrameReader::new(reader, framing::DEFAULT_PRIVATE_FRAME_LIMITS);
    let hello = framing::encode_private_frame(
      &json!({ "kind": "outbound", "outboundType": "daemon_hello" }),
      &serde_json::to_vec(&json!({ "type": "daemon_hello" })).unwrap(),
      framing::DEFAULT_PRIVATE_FRAME_LIMITS,
    )
    .unwrap();
    writer.write_all(&hello).await.unwrap();
    writer.flush().await.unwrap();
    let Some(frame) = reader.read_frame().await.unwrap() else {
      return;
    };
    let request_id = frame
      .header
      .get("requestId")
      .and_then(Value::as_str)
      .unwrap()
      .to_string();
    let response = json!({
        "type": "response",
        "id": request_id,
        "command": "peer_auth",
        "success": true,
        "data": {
            "workerInstanceId": "inst-1",
            "activeSessionId": "abc123",
            "purpose": "session_client",
        },
    });
    let frame = framing::encode_private_frame(
      &json!({ "kind": "outbound", "outboundType": "response", "requestId": request_id }),
      &serde_json::to_vec(&response).unwrap(),
      framing::DEFAULT_PRIVATE_FRAME_LIMITS,
    )
    .unwrap();
    writer.write_all(&frame).await.unwrap();
    writer.flush().await.unwrap();
    drop(writer);
  }

  async fn live_link_and_channel() -> (
    DirectLink,
    mpsc::UnboundedReceiver<DaemonClientEvent>,
    tempfile::TempDir,
  ) {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("worker.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let identity = eukhe_types::platform::socket_identity(&socket).unwrap();
    let ticket = DaemonPeerTransportTicket {
      purpose: "session_client".to_string(),
      socket_path: socket.to_string_lossy().to_string(),
      socket_identity: identity,
      worker_instance_id: "inst-1".to_string(),
      active_session_id: "abc123".to_string(),
      grant_id: "g1".to_string(),
      token: "t".to_string(),
      expires_at: "2999-01-01T00:00:00.000Z".to_string(),
    };
    tokio::spawn(async move { spawn_mock_worker(listener).await });
    let shared = Arc::new(crate::daemon_client::Shared::default());
    let (event_tx, event_rx) = mpsc::unbounded_channel();
    let link = connect_direct(ticket, shared, event_tx)
      .await
      .expect("direct link");
    (link, event_rx, dir)
  }

  #[tokio::test]
  async fn worker_death_emits_direct_link_lost() {
    let (link, mut events, _dir) = live_link_and_channel().await;
    assert!(link.is_alive());
    let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
      .await
      .unwrap()
      .unwrap();
    assert!(
      matches!(
          &event,
          DaemonClientEvent::DirectLinkLost {
              active_session_id
          } if active_session_id == "abc123"
      ),
      "unexpected event: {event:?}"
    );
  }

  #[tokio::test]
  async fn intentional_close_does_not_emit_direct_link_lost() {
    let (link, mut events, _dir) = live_link_and_channel().await;
    link.close();
    let event = tokio::time::timeout(Duration::from_millis(300), events.recv()).await;
    assert!(
      !matches!(event, Ok(Some(DaemonClientEvent::DirectLinkLost { .. }))),
      "intentional close must not emit DirectLinkLost: {event:?}"
    );
  }

  #[test]
  fn ticket_shape_gates() {
    const FRESH: &str = "2999-01-01T00:00:00.000Z";
    const STALE: &str = "2000-01-01T00:00:00.000Z";
    let (value, _dir) = ticket_json(FRESH);
    let ticket = read_session_transport_ticket(&value, "abc123").expect("valid ticket");
    assert_eq!(ticket.grant_id, "g1");

    assert!(read_session_transport_ticket(&value, "other").is_err());
    let mut expired = value;
    for expiry in [
      STALE,
      "1969-12-31T23:59:59.999Z",
      "2999-02-29T00:00:00Z",
      "2999-01-01T00x00x00Z",
      "2999-01-01 00:00:00Z",
    ] {
      expired["expiresAt"] = json!(expiry);
      assert_eq!(
        read_session_transport_ticket(&expired, "abc123")
          .err()
          .map(|error| error.to_string())
          .as_deref(),
        Some("direct transport ticket expired"),
        "{expiry}"
      );
    }
    let (mut moved, _d3) = ticket_json(FRESH);
    moved["socketIdentity"]["ino"] = json!(1);
    assert!(read_session_transport_ticket(&moved, "abc123").is_err());
    let (mut missing, _d4) = ticket_json(FRESH);
    missing["token"] = json!("");
    assert!(read_session_transport_ticket(&missing, "abc123").is_err());
  }

  #[test]
  fn iso_parse_covers_ticket_expiry() {
    assert_eq!(iso_to_unix_ms("1970-01-01T00:00:00.000Z"), Some(0));
    assert_eq!(iso_to_unix_ms("1970-01-01T00:00:01Z"), Some(1_000));
    assert_eq!(iso_to_unix_ms("garbage"), None);
    assert_eq!(iso_to_unix_ms("2024-13-01T00:00:00Z"), None);
  }
}
