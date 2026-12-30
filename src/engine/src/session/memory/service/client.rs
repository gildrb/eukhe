use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use eukhe_platform::endpoints::is_socket_file;
use eukhe_platform::transport::{
  connect_transport, AsyncReadHalf, AsyncWriteHalf, TransportListener, TransportStream,
  ENDPOINTS_ARE_FILES,
};
use eukhe_types::daemon::MemoryUpdate;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::sync::oneshot;

use super::{ClientFrame, Outcome, Reply, ReplyFrame, Request};
use crate::session::memory::store::optional;

const CLAIM_LOCK_WAIT: Duration = Duration::from_secs(10);
const CLAIM_ATTEMPTS: u32 = 20;

pub(super) enum Claim {
  Owned(Box<dyn TransportListener>),
  Held(Box<dyn TransportStream>),
}

pub(super) async fn claim(dir: &Path) -> anyhow::Result<Claim> {
  std::fs::create_dir_all(dir)?;
  eukhe_platform::restrict_dir(dir)?;
  let lock = dir.join("lock");
  let mut attempt = 0;
  loop {
    attempt += 1;
    let outcome = {
      let _takeover = acquire_takeover_lock(&lock).await?;
      claim_locked(&lock).await
    };
    match outcome {
      Ok(claim) => return Ok(claim),
      Err(error)
        if attempt < CLAIM_ATTEMPTS
          && matches!(
            io_kind(&error),
            Some(
              std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::WouldBlock
            )
          ) =>
      {
        tokio::time::sleep(Duration::from_millis(25)).await;
      }
      Err(error) => {
        return Err(error.context(format!("cannot claim the chat lock {}", lock.display())))
      }
    }
  }
}

async fn claim_locked(lock: &Path) -> anyhow::Result<Claim> {
  if !ENDPOINTS_ARE_FILES && is_socket_file(lock) {
    if let Ok(stream) = connect_transport(lock, eukhe_bend::rules::server_peer::PEER_RULES).await {
      return Ok(Claim::Held(stream));
    }
    optional(std::fs::remove_file(lock))?;
  }
  match crate::providers::local_transport::endpoint::bind_endpoint(lock).await {
    Ok(listener) => return Ok(Claim::Owned(listener)),
    Err(bind_error) => {
      if io_kind(&bind_error) != Some(std::io::ErrorKind::AddrInUse) {
        return Err(bind_error);
      }
    }
  }
  match connect_lock(lock).await {
    Ok(stream) => Ok(Claim::Held(stream)),
    Err(connect_error) => match io_kind(&connect_error) {
      Some(std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound) => {
        optional(std::fs::remove_file(lock))?;
        Ok(Claim::Owned(
          crate::providers::local_transport::endpoint::bind_endpoint(lock).await?,
        ))
      }
      _ => Err(connect_error),
    },
  }
}

pub(super) async fn connect_lock(lock: &Path) -> anyhow::Result<Box<dyn TransportStream>> {
  connect_transport(lock, eukhe_bend::rules::server_peer::PEER_RULES).await
}

fn io_kind(error: &anyhow::Error) -> Option<std::io::ErrorKind> {
  error
    .downcast_ref::<std::io::Error>()
    .map(std::io::Error::kind)
}

async fn acquire_takeover_lock(lock: &Path) -> anyhow::Result<eukhe_platform::LockDir> {
  let deadline = tokio::time::Instant::now() + CLAIM_LOCK_WAIT;
  loop {
    match eukhe_platform::LockDir::acquire(lock, CLAIM_LOCK_WAIT) {
      Ok(guard) => return Ok(guard),
      Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
        if tokio::time::Instant::now() >= deadline {
          return Err(
            anyhow::Error::new(error)
              .context(format!("another process is claiming {}", lock.display())),
          );
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
      }
      Err(error) => return Err(error.into()),
    }
  }
}

#[derive(Debug)]
pub(super) struct Disconnected;

type Pending = std::sync::Mutex<HashMap<u64, oneshot::Sender<Outcome>>>;

pub(super) struct Client {
  outgoing: tokio::sync::mpsc::UnboundedSender<String>,
  pending: Arc<Pending>,
  closed: Arc<AtomicBool>,
  next_id: AtomicU64,
  reader: tokio::task::JoinHandle<()>,
  writer: tokio::task::JoinHandle<()>,
}

impl Drop for Client {
  fn drop(&mut self) {
    self.reader.abort();
    self.writer.abort();
  }
}

impl Client {
  pub(super) fn connect(stream: Box<dyn TransportStream>) -> Arc<Client> {
    let (read_half, write_half) = stream.split();
    let pending: Arc<Pending> = Arc::default();
    let closed = Arc::new(AtomicBool::new(false));
    let reader = tokio::spawn({
      let pending = Arc::clone(&pending);
      let closed = Arc::clone(&closed);
      async move {
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();
        while let Some(frame) = read_frame::<ReplyFrame>(&mut reader, &mut line, usize::MAX).await {
          let waiter = pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&frame.id);
          let _ = waiter.map(|waiter| waiter.send(frame.outcome));
        }
        closed.store(true, Ordering::SeqCst);
        pending
          .lock()
          .unwrap_or_else(std::sync::PoisonError::into_inner)
          .clear();
      }
    });
    let (outgoing, lines) = tokio::sync::mpsc::unbounded_channel();
    Arc::new(Client {
      outgoing,
      pending,
      closed,
      next_id: AtomicU64::new(1),
      reader,
      writer: tokio::spawn(write_lines(write_half, lines)),
    })
  }

  pub(super) fn is_closed(&self) -> bool {
    self.closed.load(Ordering::SeqCst)
  }

  pub(super) async fn request(&self, request: &Request) -> Result<Outcome, Disconnected> {
    let id = self.next_id.fetch_add(1, Ordering::SeqCst);
    let (sender, receiver) = oneshot::channel();
    self
      .pending
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .insert(id, sender);
    let sent = if self.is_closed() {
      Err(Disconnected)
    } else {
      send_frame(
        &self.outgoing,
        &ClientFrame::Request {
          id,
          request: request.clone(),
        },
      )
    };
    if let Err(error) = sent {
      self
        .pending
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&id);
      return Err(error);
    }
    let mut cancel = CancelOnDrop {
      client: self,
      id: Some(id),
    };
    let outcome = receiver.await.map_err(|_| Disconnected);
    cancel.id = None;
    outcome
  }
}

struct CancelOnDrop<'a> {
  client: &'a Client,
  id: Option<u64>,
}

impl Drop for CancelOnDrop<'_> {
  fn drop(&mut self) {
    let Some(id) = self.id else {
      return;
    };
    self
      .client
      .pending
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .remove(&id);
    let _ = send_frame(&self.client.outgoing, &ClientFrame::Cancel { id });
  }
}

pub(super) async fn read_frame<T: serde::de::DeserializeOwned>(
  reader: &mut BufReader<Box<dyn AsyncReadHalf>>,
  line: &mut String,
  max_bytes: usize,
) -> Option<T> {
  line.clear();
  let read = reader.read_line(line).await.ok()?;
  if read == 0 || read > max_bytes {
    return None;
  }
  serde_json::from_str(line.trim_end()).ok()
}

pub(super) fn send_frame(
  outgoing: &tokio::sync::mpsc::UnboundedSender<String>,
  frame: &impl serde::Serialize,
) -> Result<(), Disconnected> {
  let mut line = serde_json::to_string(frame).map_err(|_| Disconnected)?;
  line.push('\n');
  outgoing.send(line).map_err(|_| Disconnected)
}

pub(super) async fn write_lines(
  mut writer: Box<dyn AsyncWriteHalf>,
  mut lines: tokio::sync::mpsc::UnboundedReceiver<String>,
) {
  while let Some(line) = lines.recv().await {
    if writer.write_all(line.as_bytes()).await.is_err() {
      return;
    }
    if writer.flush().await.is_err() {
      return;
    }
  }
}

const SUBSCRIPTION_ID: u64 = 1;

pub(super) struct Subscription {
  lines: Lines<BufReader<Box<dyn AsyncReadHalf>>>,
  writer: Box<dyn AsyncWriteHalf>,
}

impl Subscription {
  /// # Errors
  pub(super) async fn open(dir: &Path) -> anyhow::Result<Subscription> {
    let stream = connect_lock(&dir.join("lock")).await?;
    let (read_half, mut writer) = stream.split();
    let mut line = serde_json::to_string(&ClientFrame::Request {
      id: SUBSCRIPTION_ID,
      request: Request::Subscribe,
    })?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await?;
    let mut lines = BufReader::new(read_half).lines();
    let Some(ack) = lines.next_line().await? else {
      return Err(::core::convert::Into::into(anyhow::anyhow!(
        "the chat owner hung up on a subscription"
      )));
    };
    let frame: ReplyFrame = serde_json::from_str(&ack)?;
    match (frame.id, frame.outcome) {
      (SUBSCRIPTION_ID, Outcome::Ok(Reply::Subscribed)) => Ok(Subscription { lines, writer }),
      (_, Outcome::Error(error)) => Err(anyhow::anyhow!(
        "the chat owner refused a subscription: {error}"
      )),
      (id, Outcome::Ok(reply)) => Err(anyhow::anyhow!(
        "unexpected chat memory reply to subscription {id}: {reply:?}"
      )),
    }
  }

  pub(super) async fn next(&mut self) -> Option<MemoryUpdate> {
    let line = self.lines.next_line().await.ok()??;
    let frame = serde_json::from_str::<ReplyFrame>(&line).ok()?;
    if let (SUBSCRIPTION_ID, Outcome::Ok(Reply::Update { update })) = (frame.id, frame.outcome) {
      return Some(update);
    }
    let _ = self.writer.shutdown().await;
    None
  }
}
