use std::collections::HashMap;
use std::future::poll_fn;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::task::Poll;
use std::time::Duration;

use eukhe_platform::transport::{TransportListener, TransportStream};
use eukhe_types::daemon::MemoryUpdate;
use futures::future::BoxFuture;
use tokio::io::BufReader;
use tokio::sync::oneshot;

use super::actor::{Actor, MemoryCommitError};
use super::client::{read_frame, send_frame, write_lines};
use super::{ClientFrame, Outcome, Reply, ReplyFrame, Request, Summarizer};
use crate::session::memory::view::Part;

const MAX_LINE_BYTES: usize = 64 * 1024 * 1024;

pub(super) struct OwnerHandle {
  commands: mpsc::Sender<Command>,
  server: Arc<Mutex<Option<BoxFuture<'static, ()>>>>,
  server_task: Option<tokio::task::JoinHandle<()>>,
  lock: PathBuf,
  identity: Option<eukhe_types::daemon::SocketIdentity>,
}

impl Drop for OwnerHandle {
  fn drop(&mut self) {
    if let Some(task) = &self.server_task {
      task.abort();
    }
    let _ = self.commands.send(Command::Shutdown);
    self
      .server
      .lock()
      .unwrap_or_else(std::sync::PoisonError::into_inner)
      .take();
    if self.identity.is_some() && eukhe_platform::socket_identity(&self.lock) == self.identity {
      let _ = std::fs::remove_file(&self.lock);
    }
  }
}

pub(super) enum Command {
  Request {
    request: Request,
    reply: oneshot::Sender<Outcome>,
  },
  Subscribe {
    sender: tokio::sync::mpsc::UnboundedSender<MemoryUpdate>,
  },
  Started {
    part: Part,
    build: u64,
  },
  Built {
    part: Part,
    build: u64,
    result: anyhow::Result<String>,
    input: String,
  },
  Retry {
    part: Part,
    generation: u64,
  },
  Persisted(Result<(), MemoryCommitError>),
  Shutdown,
}

fn writer_lock(dir: &Path) -> std::io::Result<std::fs::File> {
  let mut options = std::fs::OpenOptions::new();
  options.create(true).write(true).truncate(false);
  eukhe_platform::set_private_mode(&mut options);
  let file = options.open(dir.join(".writer.tmp"))?;
  file.lock()?;
  Ok(file)
}

impl OwnerHandle {
  pub(super) async fn start(
    dir: &Path,
    listener: Box<dyn TransportListener>,
    summarizer: Arc<dyn Summarizer>,
  ) -> anyhow::Result<Arc<OwnerHandle>> {
    let (commands, receiver) = mpsc::channel();
    let (ready_sender, ready) = oneshot::channel();
    let runtime = tokio::runtime::Handle::current();
    let actor_commands = commands.clone();
    let actor_dir = dir.to_path_buf();
    let lock = dir.join("lock");
    let identity = eukhe_platform::socket_identity(&lock);
    let server = serve(listener, commands.clone());
    let mut owner = OwnerHandle {
      server: Arc::new(Mutex::new(Some(Box::pin(server)))),
      server_task: None,
      commands,
      lock,
      identity,
    };
    std::thread::Builder::new()
      .name("chat-memory".to_string())
      .spawn(move || {
        let _writer = match writer_lock(&actor_dir) {
          Ok(writer) => writer,
          Err(error) => {
            let _ = ready_sender.send(Err(error.into()));
            return;
          }
        };
        if ready_sender.is_closed() {
          return;
        }
        let actor = match Actor::load(&actor_dir, summarizer, runtime, actor_commands) {
          Ok(actor) => {
            let _ = ready_sender.send(Ok(()));
            actor
          }
          Err(error) => {
            let _ = ready_sender.send(Err(error));
            return;
          }
        };
        actor.run(&receiver);
      })?;
    ready
      .await
      .map_err(|_| anyhow::anyhow!("the chat memory actor stopped while loading"))??;
    let server = Arc::clone(&owner.server);
    owner.server_task = Some(tokio::spawn(poll_fn(move |cx| {
      let mut server = server
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
      match server.as_mut() {
        Some(server) => server.as_mut().poll(cx),
        None => Poll::Ready(()),
      }
    })));
    Ok(Arc::new(owner))
  }

  pub(super) async fn request(&self, request: Request) -> anyhow::Result<Reply> {
    let (reply, receiver) = oneshot::channel();
    self
      .commands
      .send(Command::Request { request, reply })
      .map_err(|_| anyhow::anyhow!("the chat memory actor has stopped"))?;
    receiver
      .await
      .map_err(|_| anyhow::anyhow!("the chat memory actor stopped before replying"))?
      .reply()
  }

  pub(super) fn subscribe(
    &self,
  ) -> anyhow::Result<tokio::sync::mpsc::UnboundedReceiver<MemoryUpdate>> {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    self
      .commands
      .send(Command::Subscribe { sender })
      .map_err(|_| anyhow::anyhow!("the chat memory actor has stopped"))?;
    Ok(receiver)
  }
}

async fn serve(listener: Box<dyn TransportListener>, commands: mpsc::Sender<Command>) {
  let mut connections = tokio::task::JoinSet::new();
  loop {
    while connections.try_join_next().is_some() {}
    let Ok(stream) = listener.accept().await else {
      tokio::time::sleep(Duration::from_millis(100)).await;
      continue;
    };
    connections.spawn(serve_connection(stream, commands.clone()));
  }
}

async fn serve_connection(stream: Box<dyn TransportStream>, commands: mpsc::Sender<Command>) {
  let (read_half, write_half) = stream.split();
  let (replies, lines) = tokio::sync::mpsc::unbounded_channel();
  let mut tasks = tokio::task::JoinSet::new();
  tasks.spawn(write_lines(write_half, lines));
  let mut waits: HashMap<u64, tokio::task::AbortHandle> = HashMap::new();
  let mut reader = BufReader::new(read_half);
  let mut line = String::new();
  loop {
    while tasks.try_join_next().is_some() {}
    waits.retain(|_, wait| !wait.is_finished());
    let Some(frame) = read_frame(&mut reader, &mut line, MAX_LINE_BYTES).await else {
      break;
    };
    match frame {
      ClientFrame::Cancel { id } => {
        if let Some(wait) = waits.remove(&id) {
          wait.abort();
        }
      }
      ClientFrame::Request {
        id,
        request: Request::Subscribe,
      } => {
        let (sender, mut updates) = tokio::sync::mpsc::unbounded_channel();
        if commands.send(Command::Subscribe { sender }).is_err() {
          break;
        }
        let replies = replies.clone();
        let stream = tasks.spawn(async move {
          let mut reply = Reply::Subscribed;
          loop {
            let frame = ReplyFrame {
              id,
              outcome: Outcome::Ok(reply),
            };
            if send_frame(&replies, &frame).is_err() {
              return;
            }
            let Some(update) = updates.recv().await else {
              return;
            };
            reply = Reply::Update { update };
          }
        });
        waits.insert(id, stream);
      }
      ClientFrame::Request { id, request } => {
        let (reply, receiver) = oneshot::channel();
        let sent = commands.send(Command::Request { request, reply });
        if sent.is_err() {
          break;
        }
        let replies = replies.clone();
        let wait = tasks.spawn(async move {
          let outcome = receiver.await.unwrap_or_else(|_| {
            Outcome::Error("the chat memory actor stopped before replying".to_string())
          });
          let _ = send_frame(&replies, &ReplyFrame { id, outcome });
        });
        waits.insert(id, wait);
      }
    }
  }
  tasks.abort_all();
}
