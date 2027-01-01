use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use eukhe_platform::framing::PrivateFrameReader;
use eukhe_platform::transport::connect_transport;
use eukhe_types::daemon::{framing, DaemonPeerCommand, DaemonPeerTransportTicket};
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
  let Some(current) = eukhe_platform::socket_identity(Path::new(&ticket.socket_path)) else {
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

  let mut reader = PrivateFrameReader::new(reader, framing::DEFAULT_PRIVATE_FRAME_LIMITS);
  let mut writer = writer;
  let Some(hello) = timeout(Duration::from_millis(HELLO_TIMEOUT_MS), reader.read_frame())
    .await
    .map_err(|_| anyhow!("timed out waiting for the session worker hello"))?
    .context("session worker closed before its hello")?
  else {
    return Err(::core::convert::Into::into(anyhow!(
      "session worker closed before its hello"
    )));
  };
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
    crate::daemon_client::Peer::Session,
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
  reader: &mut PrivateFrameReader<R>,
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
#[path = "direct_transport_tests.rs"]
mod tests;
