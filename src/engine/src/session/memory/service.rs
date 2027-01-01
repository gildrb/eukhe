mod actor;
mod client;
mod owner;
mod prefix_gate;
mod race;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod waits;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, SystemTime};

use eukhe_durable::types::ConversationId;
use eukhe_types::daemon::MemoryUpdate;
use eukhe_types::pi_ai::ImageContent;
use tokio::sync::Mutex;

use super::compactor::Summarizer;
use super::view::pieces;
use super::{AppendKey, Kind};
use client::{claim, connect_lock, Claim, Client, Subscription};
use owner::OwnerHandle;
use race::{race, Exits, Raced};

const RESUBSCRIBE_DELAY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderedView {
  pub messages: u64,
  pub text: String,
}

impl RenderedView {
  #[must_use]
  pub fn pieces(&self) -> Vec<String> {
    pieces(&self.text)
  }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Zoomed {
  pub text: String,
  pub images: Vec<ImageContent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyedAppend {
  Written(u64),
  AlreadyLogged(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryStatus {
  pub messages: u64,
  pub nodes: u64,
  pub view_lines: u64,
  pub view_bytes: u64,
  pub unsummarized: u64,
  pub running: u64,
  pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportItem {
  pub kind: Kind,
  pub text: String,
  pub date: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", rename_all_fields = "camelCase")]
enum Request {
  Append {
    kind: Kind,
    text: String,
    date: String,
    dedupe: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<AppendKey>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    images: Vec<ImageContent>,
  },
  Import {
    items: Vec<ImportItem>,
  },
  SettledRender {
    #[serde(default = "default_settle_ms")]
    within_ms: u64,
    #[serde(default)]
    verbatim: u64,
  },
  Render,
  Zoom {
    id: u64,
    count: u64,
  },
  Date {
    id: u64,
  },
  Tree {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    node: Option<eukhe_types::daemon::MemoryZoom>,
  },
  Status,
  Persist,
  Parts,
  Close {
    within_ms: u64,
  },
  Subscribe,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
  tag = "reply",
  rename_all = "snake_case",
  rename_all_fields = "camelCase"
)]
enum Reply {
  Appended {
    id: u64,
  },
  AlreadyAppended {
    id: u64,
  },
  Imported {
    first: u64,
    count: u64,
  },
  Rendered {
    view: RenderedView,
  },
  Text {
    text: String,
  },
  Zoomed {
    zoomed: Zoomed,
  },
  Status {
    status: MemoryStatus,
  },
  Tree {
    level: eukhe_types::daemon::MemoryTreeLevel,
  },
  Persisting,
  Closed,
  Parts {
    parts: Vec<(u32, u64)>,
  },
  Subscribed,
  Update {
    update: MemoryUpdate,
  },
}

impl Reply {
  fn rendered(self) -> anyhow::Result<RenderedView> {
    match self {
      Reply::Rendered { view } => Ok(view),
      other => Err(unexpected(&other)),
    }
  }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
enum ClientFrame {
  Request { id: u64, request: Request },
  Cancel { id: u64 },
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Outcome {
  Ok(Reply),
  Error(String),
}

impl From<anyhow::Result<Reply>> for Outcome {
  fn from(result: anyhow::Result<Reply>) -> Self {
    result.map_or_else(|error| Self::Error(format!("{error:#}")), Self::Ok)
  }
}

impl Outcome {
  fn reply(self) -> anyhow::Result<Reply> {
    match self {
      Self::Ok(reply) => Ok(reply),
      Self::Error(error) => Err(anyhow::anyhow!(error)),
    }
  }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct ReplyFrame {
  id: u64,
  outcome: Outcome,
}

#[derive(Clone)]
pub struct Memory {
  inner: Arc<Inner>,
}

impl std::fmt::Debug for Memory {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("Memory")
      .field("dir", &self.inner.dir)
      .finish_non_exhaustive()
  }
}

struct Inner {
  dir: PathBuf,
  summarizer: Arc<dyn Summarizer>,
  link: Mutex<Option<Link>>,
  session: Option<RwLock<Option<(ConversationId, Memory)>>>,
}

#[derive(Clone)]
enum Link {
  Owner(Arc<OwnerHandle>),
  Client(Arc<Client>),
}

impl Memory {
  /// # Errors
  pub async fn open(
    dir: impl Into<PathBuf>,
    summarizer: Arc<dyn Summarizer>,
  ) -> anyhow::Result<Memory> {
    let memory = Memory {
      inner: Arc::new(Inner {
        dir: dir.into(),
        summarizer,
        link: Mutex::new(None),
        session: None,
      }),
    };
    memory.link().await?;
    Ok(memory)
  }

  #[must_use]
  pub fn for_session(agent_dir: &Path, summarizer: Arc<dyn Summarizer>) -> Self {
    Self {
      inner: Arc::new(Inner {
        dir: agent_dir.to_owned(),
        summarizer,
        link: Mutex::new(None),
        session: Some(RwLock::new(None)),
      }),
    }
  }

  pub(crate) fn is_session(&self) -> bool {
    self.inner.session.is_some()
  }

  pub(crate) async fn bind(
    &self,
    conversation: ConversationId,
    thread: &str,
  ) -> anyhow::Result<()> {
    let Some(session) = &self.inner.session else {
      anyhow::bail!("cannot bind a standalone chat");
    };
    let dir = super::session_chat_dir(&self.inner.dir, thread);
    if self
      .selected(Some(conversation))
      .is_ok_and(|memory| memory.dir() == dir)
    {
      return Ok(());
    }
    let memory = Self::open(dir, Arc::clone(&self.inner.summarizer)).await?;
    *session.write().unwrap_or_else(PoisonError::into_inner) = Some((conversation, memory));
    Ok(())
  }

  pub(crate) fn unbind_session(&self) {
    if let Some(session) = &self.inner.session {
      let previous = session
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
      drop(previous);
    }
  }

  pub(crate) fn selected(&self, conversation: Option<ConversationId>) -> anyhow::Result<Self> {
    let Some(session) = &self.inner.session else {
      return Ok(self.clone());
    };
    let selected = session.read().unwrap_or_else(PoisonError::into_inner);
    let Some((id, memory)) = &*selected else {
      anyhow::bail!("the session chat has not opened");
    };
    if conversation.is_some_and(|requested| requested != *id) {
      anyhow::bail!("the session has changed conversations");
    }
    Ok(memory.clone())
  }

  #[must_use]
  pub fn dir(&self) -> &Path {
    &self.inner.dir
  }

  pub async fn owns(&self) -> bool {
    let Ok(memory) = self.selected(None) else {
      return false;
    };
    let slot = memory.inner.link.lock().await;
    matches!(&*slot, Some(Link::Owner(_)))
  }

  /// # Errors
  pub async fn append(&self, kind: Kind, text: &str) -> anyhow::Result<u64> {
    let date = eukhe_platform::local_time(SystemTime::now())?.rfc3339();
    match self
      .request(Request::Append {
        kind,
        text: text.to_string(),
        date,
        dedupe: false,
        key: None,
        images: Vec::new(),
      })
      .await?
    {
      Reply::Appended { id } => Ok(id),
      other => Err(unexpected(&other)),
    }
  }

  /// # Errors
  pub async fn append_keyed(
    &self,
    kind: Kind,
    text: &str,
    images: Vec<ImageContent>,
    key: AppendKey,
  ) -> anyhow::Result<KeyedAppend> {
    let date = eukhe_platform::local_time(SystemTime::now())?.rfc3339();
    match self
      .request(Request::Append {
        kind,
        text: text.to_string(),
        date,
        dedupe: false,
        key: Some(key),
        images,
      })
      .await?
    {
      Reply::Appended { id } => Ok(KeyedAppend::Written(id)),
      Reply::AlreadyAppended { id } => Ok(KeyedAppend::AlreadyLogged(id)),
      other => Err(unexpected(&other)),
    }
  }

  /// # Errors
  #[tracing::instrument(name = "chat_memory.settled_history", skip_all)]
  pub async fn settled_history(
    &self,
    within: Duration,
    verbatim: u64,
  ) -> anyhow::Result<RenderedView> {
    let within_ms = u64::try_from(within.as_millis()).unwrap_or(u64::MAX);
    self
      .request(Request::SettledRender {
        within_ms,
        verbatim,
      })
      .await?
      .rendered()
  }

  /// # Errors
  pub async fn render(&self) -> anyhow::Result<RenderedView> {
    self.request(Request::Render).await?.rendered()
  }

  /// # Errors
  pub async fn zoom(&self, id: u64, count: u64) -> anyhow::Result<Zoomed> {
    match self.request(Request::Zoom { id, count }).await? {
      Reply::Zoomed { zoomed } => Ok(zoomed),
      other => Err(unexpected(&other)),
    }
  }

  /// # Errors
  pub async fn date(&self, id: u64) -> anyhow::Result<String> {
    match self.request(Request::Date { id }).await? {
      Reply::Text { text } => Ok(text),
      other => Err(unexpected(&other)),
    }
  }

  /// # Errors
  pub async fn tree(
    &self,
    node: Option<eukhe_types::daemon::MemoryZoom>,
  ) -> anyhow::Result<eukhe_types::daemon::MemoryTreeLevel> {
    match self.request(Request::Tree { node }).await? {
      Reply::Tree { level } => Ok(level),
      other => Err(unexpected(&other)),
    }
  }

  /// # Errors
  pub async fn status(&self) -> anyhow::Result<MemoryStatus> {
    match self.request(Request::Status).await? {
      Reply::Status { status } => Ok(status),
      other => Err(unexpected(&other)),
    }
  }

  /// # Errors
  pub async fn persist(&self) -> anyhow::Result<()> {
    match self.request(Request::Persist).await? {
      Reply::Persisting => Ok(()),
      other => Err(unexpected(&other)),
    }
  }

  /// # Errors
  pub async fn finish_calls(&self, within: Duration) -> anyhow::Result<()> {
    let owner = {
      let memory = self.selected(None)?;
      let slot = memory.inner.link.lock().await;
      let Some(Link::Owner(owner)) = slot.as_ref() else {
        return Ok(());
      };
      Arc::clone(owner)
    };
    let within_ms = u64::try_from(within.as_millis()).unwrap_or(u64::MAX);
    match owner.request(Request::Close { within_ms }).await? {
      Reply::Closed => Ok(()),
      other => Err(unexpected(&other)),
    }
  }

  /// # Errors
  pub async fn subscribe(&self) -> anyhow::Result<MemoryUpdates> {
    Ok(MemoryUpdates {
      source: self.update_source().await?,
      memory: self.clone(),
    })
  }

  async fn update_source(&self) -> anyhow::Result<UpdateSource> {
    let memory = self.selected(None)?;
    for _ in 0..4 {
      match memory.link().await? {
        Link::Owner(owner) => return owner.subscribe().map(UpdateSource::Local),
        Link::Client(client) => {
          if let Ok(subscription) = Subscription::open(memory.dir()).await {
            return Ok(UpdateSource::Remote(subscription));
          }
          memory.forget(&client).await;
        }
      }
    }
    anyhow::bail!(
      "the chat memory at {} keeps losing its owner",
      memory.dir().display()
    )
  }

  pub(crate) async fn import(&self, items: Vec<ImportItem>) -> anyhow::Result<(u64, u64)> {
    match self.request(Request::Import { items }).await? {
      Reply::Imported { first, count } => Ok((first, count)),
      other => Err(unexpected(&other)),
    }
  }

  async fn request(&self, mut request: Request) -> anyhow::Result<Reply> {
    let memory = self.selected(None)?;
    let deadline = Some(request.reply_deadline());
    for _ in 0..4 {
      let client = match memory.link().await? {
        Link::Owner(owner) => return owner.request(request).await,
        Link::Client(client) => client,
      };
      if let Ok(outcome) = answered(deadline, client.request(&request)).await? {
        return outcome.reply();
      }
      memory.forget(&client).await;
      match &mut request {
        Request::Append { dedupe, .. } => *dedupe = true,
        Request::Import { .. } => anyhow::bail!(
          "the chat owner went away during an import; nothing after the last \
                                 reply is certain: check `chat status` before importing again"
        ),
        Request::Subscribe => {
          anyhow::bail!("the chat owner went away during a subscription request")
        }
        Request::SettledRender { .. }
        | Request::Render
        | Request::Zoom { .. }
        | Request::Date { .. }
        | Request::Tree { .. }
        | Request::Status
        | Request::Persist
        | Request::Close { .. }
        | Request::Parts => {}
      }
    }
    anyhow::bail!(
      "the chat memory at {} keeps losing its owner",
      memory.dir().display()
    )
  }

  async fn link(&self) -> anyhow::Result<Link> {
    let mut slot = self.inner.link.lock().await;
    if let Some(link) = slot.as_ref() {
      return Ok(link.clone());
    }
    let link = match claim(&self.inner.dir).await? {
      Claim::Owned(listener) => Link::Owner(
        OwnerHandle::start(
          &self.inner.dir,
          listener,
          Arc::clone(&self.inner.summarizer),
        )
        .await?,
      ),
      Claim::Held(stream) => Link::Client(Client::connect(stream)),
    };
    *slot = Some(link.clone());
    Ok(link)
  }

  async fn forget(&self, client: &Arc<Client>) {
    let mut slot = self.inner.link.lock().await;
    if matches!(slot.as_ref(), Some(Link::Client(current)) if Arc::ptr_eq(current, client)) {
      *slot = None;
    }
  }

  async fn forget_if_closed(&self) {
    let mut slot = self.inner.link.lock().await;
    if matches!(slot.as_ref(), Some(Link::Client(current)) if current.is_closed()) {
      *slot = None;
    }
  }
}

pub struct MemoryUpdates {
  memory: Memory,
  source: UpdateSource,
}

enum UpdateSource {
  Local(tokio::sync::mpsc::UnboundedReceiver<MemoryUpdate>),
  Remote(Subscription),
}

impl std::fmt::Debug for MemoryUpdates {
  fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    formatter
      .debug_struct("MemoryUpdates")
      .field("memory", &self.memory)
      .finish_non_exhaustive()
  }
}

impl MemoryUpdates {
  /// # Errors
  pub async fn next(&mut self) -> anyhow::Result<MemoryUpdate> {
    loop {
      let update = match &mut self.source {
        UpdateSource::Local(updates) => updates.recv().await,
        UpdateSource::Remote(subscription) => subscription.next().await,
      };
      if let Some(update) = update {
        return Ok(update);
      }
      tokio::time::sleep(RESUBSCRIBE_DELAY).await;
      self.memory.selected(None)?.forget_if_closed().await;
      self.source = self.memory.update_source().await?;
    }
  }
}

const PARTS_PROBE_DEADLINE: Duration = Duration::from_millis(250);

pub(crate) async fn live_parts(dir: &Path) -> Option<Vec<(u32, u64)>> {
  let probe = async {
    let stream = connect_lock(&dir.join("lock")).await.ok()?;
    let client = Client::connect(stream);
    client.request(&Request::Parts).await.ok()
  };
  let Ok(Some(Outcome::Ok(Reply::Parts { parts }))) =
    answered(Some(PARTS_PROBE_DEADLINE), probe).await
  else {
    return None;
  };
  Some(parts)
}

const REPLY_DEADLINE: Duration = Duration::from_secs(30);

const IMPORT_ITEM_DEADLINE: Duration = Duration::from_millis(100);

impl Request {
  fn reply_deadline(&self) -> Duration {
    match self {
      Request::SettledRender { within_ms, .. } | Request::Close { within_ms } => {
        Duration::from_millis(*within_ms).saturating_add(REPLY_DEADLINE)
      }
      Request::Import { items } => {
        IMPORT_ITEM_DEADLINE * u32::try_from(items.len()).unwrap_or(u32::MAX) + REPLY_DEADLINE
      }
      Request::Append { .. }
      | Request::Render
      | Request::Zoom { .. }
      | Request::Date { .. }
      | Request::Tree { .. }
      | Request::Status
      | Request::Persist
      | Request::Parts
      | Request::Subscribe => REPLY_DEADLINE,
    }
  }
}

async fn answered<T>(
  deadline: Option<Duration>,
  answer: impl Future<Output = T>,
) -> anyhow::Result<T> {
  let now = tokio::time::Instant::now();
  let exits = Exits {
    deadline: deadline.map(|deadline| {
      now
        .checked_add(deadline)
        .unwrap_or_else(|| now + Duration::from_secs(u64::from(u32::MAX)))
    }),
    signal: None,
  };
  match race(answer, exits).await {
    Raced::Done(answer) => Ok(answer),
    Raced::Expired => Err(anyhow::anyhow!(
      "the chat memory owner did not answer within {} s: it is stuck (the request may \
             still run)",
      deadline.map_or(0, |deadline| deadline.as_secs())
    )),
    Raced::Cancelled(reason) => Err(anyhow::anyhow!(
      "the chat memory request was cancelled: {reason}"
    )),
  }
}

fn unexpected(reply: &Reply) -> anyhow::Error {
  anyhow::anyhow!("unexpected chat memory reply: {reply:?}")
}

fn default_settle_ms() -> u64 {
  u64::try_from(super::SETTLE_TIMEOUT.as_millis()).unwrap_or(u64::MAX)
}

#[tokio::test(start_paused = true)]
async fn live_parts_abandons_a_stuck_owner_before_a_second() -> anyhow::Result<()> {
  let dir = tempfile::tempdir()?;
  let _stuck = eukhe_platform::transport::bind_transport(
    &dir.path().join("lock"),
    eukhe_bend::rules::fsmode::peer_verdict,
  )
  .await?;
  let start = tokio::time::Instant::now();
  assert_eq!(live_parts(dir.path()).await, None);
  assert!(start.elapsed() < Duration::from_secs(1));
  Ok(())
}
