//! The chat's single owner and its clients (spec §1 "One process owns a
//! chat", §4 the compactor, §6 the turn's wait).
//!
//! The first process that binds `chat/lock` owns the chat for its whole
//! life: it loads the files and the saved view, runs the compactor, and is
//! the only writer. Every other process connects to the same socket and
//! sends JSON-line requests. When the owner dies, its socket refuses
//! connections: the next request deletes the stale socket and takes
//! ownership over.
//!
//! A turn's view comes from one owner step: the owner answers
//! [`Memory::settled_history`] in the same step that sees every line it
//! keeps built, so no append can slip a placeholder in between (§6). The
//! compactor builds a line only once such a request asks for it (the due
//! mark, `laws/optchat.bend` H4). Many windows are one chat, and its root
//! turns run one at a time: the owner hands out the root-turn lease
//! ([`turn`]).
//!
//! The owner handles one connection's requests in the order they arrive.
//! A client that stops waiting for a reply says so, and the owner drops
//! the wait. A subscriber gets the compactor's progress
//! ([`MemoryUpdate`]) on a connection of its own.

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
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use eukhe_types::daemon::MemoryUpdate;
use eukhe_types::pi_ai::ImageContent;
use tokio::sync::Mutex;

use super::compactor::Summarizer;
use super::view::pieces;
use super::{AppendKey, Kind};
use client::{claim, connect_lock, Claim, Client, Disconnected, Subscription};
use owner::OwnerHandle;
use race::{race, Exits, Raced};

/// How long a subscription waits before it reconnects to a new owner.
const RESUBSCRIBE_DELAY: Duration = Duration::from_millis(250);

/// The agent's view, rendered.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderedView {
    /// Messages the view covers (`T`).
    pub messages: u64,
    /// `<chat>`, one `id+n|text` line per part, `</chat>`.
    pub text: String,
}

impl RenderedView {
    /// The view cut after its last whole block of [`super::BLOCK`] lines:
    /// the first piece carries the view's cache mark (§3.3).
    #[must_use]
    pub fn pieces(&self) -> Vec<String> {
        pieces(&self.text)
    }
}

/// What `zoom` gives: lines or a message as text, and the images of a
/// message zoomed whole (§5: `zoom(id, 1)` gives message id whole, with its
/// images).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Zoomed {
    pub text: String,
    pub images: Vec<ImageContent>,
}

/// What a keyed append ([`Memory::append_keyed`]) did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyedAppend {
    /// Logged now, as this message id.
    Written(u64),
    /// The log already held the key: nothing written. The id is the newest
    /// message of the key's scope.
    AlreadyLogged(u64),
}

/// A snapshot of the chat for status displays.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryStatus {
    pub messages: u64,
    pub nodes: u64,
    pub view_lines: u64,
    pub view_bytes: u64,
    /// Messages whose view line is not summarized yet.
    pub unsummarized: u64,
    /// Compactor calls running, waiting for their prefix's writer, or
    /// failed and waiting to be tried again.
    pub running: u64,
    /// The newest unresolved failure: saving the view, else the compactor.
    pub last_error: Option<String>,
}

/// One imported message.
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
    /// Log one message. `dedupe` re-sends after a lost connection: a copy
    /// with the same kind, date and text among the newest messages is
    /// answered instead of written twice. A `key` makes the append
    /// idempotent across processes and restarts: a key at or below its
    /// scope's newest logged key is answered `AlreadyAppended`.
    Append {
        kind: Kind,
        text: String,
        date: String,
        dedupe: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<AppendKey>,
        /// The images the message carried, kept beside the log.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<ImageContent>,
    },
    /// Log a batch at once (all or nothing).
    Import {
        items: Vec<ImportItem>,
    },
    /// The view of the history that scrolled out of a transcript still
    /// holding the chat's last `verbatim` messages (all of it for 0): wait
    /// until every line it keeps is a summary, then render those lines in
    /// the same owner step; after `within_ms`, render them as they are,
    /// each line not built yet as its input cut to [`super::NODE`] bytes
    /// (H2.3). The request raises the due mark to the lines it keeps.
    SettledRender {
        #[serde(default = "default_settle_ms")]
        within_ms: u64,
        #[serde(default)]
        verbatim: u64,
    },
    /// The view as it is now, placeholders included.
    Render,
    Zoom {
        id: u64,
        count: u64,
    },
    Date {
        id: u64,
    },
    /// One level of the tree for a reader: the view's lines (`node`
    /// `None`), or what line `node` opens into.
    Tree {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<eukhe_types::daemon::MemoryZoom>,
    },
    Status,
    Persist,
    Parts,
    /// The session closes: start no compactor call from now on (until a
    /// turn waits for the view again) and answer once the running calls
    /// have ended, or once `within_ms` passes.
    Close {
        within_ms: u64,
    },
    /// Stream every update on this connection, as `Update` replies under
    /// the request's id, until it closes.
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
    /// A keyed append whose key the log already holds: nothing written;
    /// `id` is the newest message of the key's scope.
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
    /// The running compactor calls ended, or the close's wait passed.
    Closed,
    Parts {
        parts: Vec<(u32, u64)>,
    },
    /// A subscription is registered: every update from here on reaches
    /// it, and so does the effect of any request sent after this reply.
    Subscribed,
    /// One update of a subscription.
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

/// One line a client sends.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
enum ClientFrame {
    Request {
        id: u64,
        request: Request,
    },
    /// The client stopped waiting for request `id`: the owner drops the
    /// wait.
    Cancel {
        id: u64,
    },
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Ok(Reply),
    Error(String),
}

impl From<anyhow::Result<Reply>> for Outcome {
    fn from(result: anyhow::Result<Reply>) -> Self {
        match result {
            Ok(reply) => Self::Ok(reply),
            Err(error) => Self::Error(format!("{error:#}")),
        }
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

/// A handle on the chat memory: the owner's actor in this process, or a
/// client of the owner in another. Cheap to clone.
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
}

#[derive(Clone)]
enum Link {
    Owner(Arc<OwnerHandle>),
    Client(Arc<Client>),
}

impl Memory {
    /// Open the chat in `dir`: own it when no live process does, else
    /// become a client of the owner. Must run inside a tokio runtime (the
    /// owner runs its compactor on it).
    ///
    /// # Errors
    ///
    /// Returns an error when the directory cannot be created, the files
    /// cannot be loaded, or the lock socket can be neither bound nor
    /// reached.
    pub async fn open(
        dir: impl Into<PathBuf>,
        summarizer: Arc<dyn Summarizer>,
    ) -> anyhow::Result<Memory> {
        let memory = Memory {
            inner: Arc::new(Inner {
                dir: dir.into(),
                summarizer,
                link: Mutex::new(None),
            }),
        };
        memory.link().await?;
        Ok(memory)
    }

    /// The chat directory.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    /// Whether this process owns the chat right now.
    pub async fn owns(&self) -> bool {
        matches!(&*self.inner.link.lock().await, Some(Link::Owner(_)))
    }

    /// Log one message (written and fsynced before this returns). Returns
    /// its id.
    ///
    /// # Errors
    ///
    /// Returns an error when the message cannot be written.
    pub async fn append(&self, kind: Kind, text: &str) -> anyhow::Result<u64> {
        let date = crate::platform::local_time(SystemTime::now())?.rfc3339();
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

    /// Log one message once per `key` (written and fsynced before this
    /// returns), with the images it carried: the owner answers
    /// [`KeyedAppend::AlreadyLogged`] when the log already holds a message
    /// of the key's scope at or past `key.seq`, across owner restarts too
    /// (the key is stored on the line). A logger that numbers its messages
    /// per scope in order may so re-send what it is unsure about after a
    /// crash.
    ///
    /// # Errors
    ///
    /// Returns an error when the message cannot be written.
    pub async fn append_keyed(
        &self,
        kind: Kind,
        text: &str,
        images: Vec<ImageContent>,
        key: AppendKey,
    ) -> anyhow::Result<KeyedAppend> {
        let date = crate::platform::local_time(SystemTime::now())?.rfc3339();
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

    /// The view of the history that scrolled out of a transcript still
    /// holding the chat's last `verbatim` messages (`verbatim` 0: the whole
    /// view): its leading lines that start before `end = T - verbatim`
    /// (a line reaching past it stays whole; the compiled core decides,
    /// `laws/thread.bend`), framed as the view is, `messages` = `end`. A
    /// view with no such line is empty: no lines, no frame.
    ///
    /// The compactor builds a line only once a request like this one asks
    /// for it (the due mark, `laws/optchat.bend` H4): nothing runs while
    /// everything still fits in the transcript. The answer comes once each
    /// kept line is a summary (§6), rendered in the same owner step that
    /// sees it so, so no append slips a placeholder in between. Once
    /// `within` passes, missing summaries use excerpts instead (H2.3).
    /// Both paths fit [`super::VIEW_CEILING`] bytes including framing;
    /// older lines can appear as larger zoomable ranges while merges lag.
    /// Dropping the future cancels the wait, across processes too.
    ///
    /// # Errors
    ///
    /// Returns an error when the owner cannot be reached or cannot read
    /// the log.
    #[tracing::instrument(name = "chat_memory.settled_history", skip_all)]
    pub async fn settled_history(
        &self,
        within: Duration,
        verbatim: u64,
    ) -> anyhow::Result<RenderedView> {
        let within_ms = u64::try_from(within.as_millis()).unwrap_or(u64::MAX);
        self.request(Request::SettledRender {
            within_ms,
            verbatim,
        })
        .await?
        .rendered()
    }

    /// The view as it is now: a line not summarized yet shows the
    /// placeholder. A turn reads [`Memory::settled_history`] instead.
    ///
    /// # Errors
    ///
    /// Returns an error when the owner cannot be reached.
    pub async fn render(&self) -> anyhow::Result<RenderedView> {
        self.request(Request::Render).await?.rendered()
    }

    /// `zoom(id, n)`: the two lines under `id+n`, or message `id` whole
    /// with its images when `n = 1`, or `No line id+n.`.
    ///
    /// # Errors
    ///
    /// Returns an error when the message or its images cannot be read back
    /// or the owner cannot be reached.
    pub async fn zoom(&self, id: u64, count: u64) -> anyhow::Result<Zoomed> {
        match self.request(Request::Zoom { id, count }).await? {
            Reply::Zoomed { zoomed } => Ok(zoomed),
            other => Err(unexpected(&other)),
        }
    }

    /// `date(id)`: the local date and time of message `id`.
    ///
    /// # Errors
    ///
    /// Returns an error when the owner cannot be reached.
    pub async fn date(&self, id: u64) -> anyhow::Result<String> {
        match self.request(Request::Date { id }).await? {
            Reply::Text { text } => Ok(text),
            other => Err(unexpected(&other)),
        }
    }

    /// One level of the memory tree for a reader (the `/memory` tree, the
    /// dashboard): the view's lines when `node` is `None`, else the two
    /// lines under `node`, or its message when it covers one; every line
    /// dated, with its kinds and its summary when built. Reads only.
    ///
    /// # Errors
    ///
    /// Returns an error when the owner cannot be reached or a message
    /// cannot be read back.
    pub async fn tree(
        &self,
        node: Option<eukhe_types::daemon::MemoryZoom>,
    ) -> anyhow::Result<eukhe_types::daemon::MemoryTreeLevel> {
        match self.request(Request::Tree { node }).await? {
            Reply::Tree { level } => Ok(level),
            other => Err(unexpected(&other)),
        }
    }

    /// A snapshot for status displays.
    ///
    /// # Errors
    ///
    /// Returns an error when the owner cannot be reached.
    pub async fn status(&self) -> anyhow::Result<MemoryStatus> {
        match self.request(Request::Status).await? {
            Reply::Status { status } => Ok(status),
            other => Err(unexpected(&other)),
        }
    }

    /// Commit the chat directory with git in the background (eukhe's own
    /// backup, beside the spec); failures are reported by the owner.
    ///
    /// # Errors
    ///
    /// Returns an error when the owner cannot be reached.
    pub async fn persist(&self) -> anyhow::Result<()> {
        match self.request(Request::Persist).await? {
            Reply::Persisting => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    /// The session closes: the owner in this process starts no compactor
    /// call from now on and lets the running ones finish, up to `within`,
    /// so their lines are kept rather than asked again by the next process.
    /// Without an owner here, nothing to do: the owning process goes on.
    ///
    /// # Errors
    ///
    /// Returns an error when the owner has stopped.
    pub async fn finish_calls(&self, within: Duration) -> anyhow::Result<()> {
        let owner = match &*self.inner.link.lock().await {
            Some(Link::Owner(owner)) => Arc::clone(owner),
            Some(Link::Client(_)) | None => return Ok(()),
        };
        let within_ms = u64::try_from(within.as_millis()).unwrap_or(u64::MAX);
        match owner.request(Request::Close { within_ms }).await? {
            Reply::Closed => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    /// The compactor's progress from now on, from whichever process owns
    /// the chat (display only: never log an update or send it to a model).
    ///
    /// # Errors
    ///
    /// Returns an error when the owner can be neither reached nor become
    /// this process.
    pub async fn subscribe(&self) -> anyhow::Result<MemoryUpdates> {
        Ok(MemoryUpdates {
            source: self.update_source().await?,
            memory: self.clone(),
        })
    }

    async fn update_source(&self) -> anyhow::Result<UpdateSource> {
        for _ in 0..4 {
            match self.link().await? {
                Link::Owner(owner) => return owner.subscribe().map(UpdateSource::Local),
                Link::Client(client) => match Subscription::open(&self.inner.dir).await {
                    Ok(subscription) => return Ok(UpdateSource::Remote(subscription)),
                    // The owner is gone: take over or reach the next one.
                    Err(_) => self.forget(&client).await,
                },
            }
        }
        anyhow::bail!(
            "the chat memory at {} keeps losing its owner",
            self.inner.dir.display()
        )
    }

    /// Log a batch at once. Returns the first id and the count.
    pub(crate) async fn import(&self, items: Vec<ImportItem>) -> anyhow::Result<(u64, u64)> {
        match self.request(Request::Import { items }).await? {
            Reply::Imported { first, count } => Ok((first, count)),
            other => Err(unexpected(&other)),
        }
    }

    async fn request(&self, mut request: Request) -> anyhow::Result<Reply> {
        let deadline = Some(request.reply_deadline());
        for _ in 0..4 {
            let client = match self.link().await? {
                Link::Owner(owner) => return owner.request(request).await,
                Link::Client(client) => client,
            };
            if let Ok(outcome) = answered(deadline, client.request(&request)).await? {
                return outcome.reply();
            }
            self.forget(&client).await;
            match &mut request {
                Request::Append { dedupe, .. } => *dedupe = true,
                Request::Import { .. } => anyhow::bail!(
                    "the chat owner went away during an import; nothing after the last \
                                 reply is certain: check `chat status` before importing again"
                ),
                // A subscription has its own connection.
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
            self.inner.dir.display()
        )
    }

    /// The current link, established when there is none.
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

    /// Drop the client link when its connection is gone, so the next
    /// request takes over or reaches the next owner.
    async fn forget_if_closed(&self) {
        let mut slot = self.inner.link.lock().await;
        if matches!(slot.as_ref(), Some(Link::Client(current)) if current.is_closed()) {
            *slot = None;
        }
    }
}

/// The compactor's progress ([`Memory::subscribe`]): it follows the chat
/// across owner changes (an update sent while the owner changed hands is
/// lost).
pub struct MemoryUpdates {
    memory: Memory,
    source: UpdateSource,
}

enum UpdateSource {
    /// This process owns the chat.
    Local(tokio::sync::mpsc::UnboundedReceiver<MemoryUpdate>),
    /// Another process does.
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
    /// The next update.
    ///
    /// # Errors
    ///
    /// Returns an error when, after the owner went away, the chat can be
    /// neither reached nor owned.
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
            self.memory.forget_if_closed().await;
            self.source = self.memory.update_source().await?;
        }
    }
}

/// The live owner's view parts, when an owner answers on `dir/lock`. Never
/// claims ownership: a reader must not start a compactor.
pub(crate) async fn live_parts(dir: &Path) -> Option<Vec<(u32, u64)>> {
    let stream = connect_lock(&dir.join("lock")).await.ok()?;
    let client = Client::connect(stream);
    match answered(
        Some(Request::Parts.reply_deadline()),
        client.request(&Request::Parts),
    )
    .await
    {
        Ok(Ok(Outcome::Ok(Reply::Parts { parts }))) => Some(parts),
        Ok(Ok(Outcome::Ok(_) | Outcome::Error(_)) | Err(Disconnected)) | Err(_) => None,
    }
}

/// How long an owner in another process may take to answer a request
/// that waits for nothing but the owner's own work. Past it the owner
/// counts as stuck (H6.1). This process's own owner has no deadline: its
/// actor thread is this process's own work (a stuck disk stalls it either
/// way), and a paused test clock would fire a tokio deadline while the
/// thread works; the run's cancel still ends the wait (H4.6).
const REPLY_DEADLINE: Duration = Duration::from_secs(30);

/// What an import may add to [`REPLY_DEADLINE`] per item: the owner logs
/// each item with its own write and fsync, and a slow disk's fsync takes
/// up to this long. A full batch (500 items) waits up to 80 s.
const IMPORT_ITEM_DEADLINE: Duration = Duration::from_millis(100);

impl Request {
    /// The wait for the reply of an owner in another process:
    /// [`REPLY_DEADLINE`], on top of the settle deadline for a settled
    /// view and of [`IMPORT_ITEM_DEADLINE`] per item for an import.
    fn reply_deadline(&self) -> Duration {
        match self {
            Request::SettledRender { within_ms, .. } | Request::Close { within_ms } => {
                Duration::from_millis(*within_ms).saturating_add(REPLY_DEADLINE)
            }
            Request::Import { items } => {
                IMPORT_ITEM_DEADLINE * u32::try_from(items.len()).unwrap_or(u32::MAX)
                    + REPLY_DEADLINE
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

/// The answer of an owner in another process, raced against `deadline`
/// (`None`: none). A miss is an error the caller shows; the dropped wait
/// tells the owner to drop it too, but the request may still run.
async fn answered<T>(
    deadline: Option<Duration>,
    answer: impl Future<Output = T>,
) -> anyhow::Result<T> {
    let now = tokio::time::Instant::now();
    // A huge `memory.settleTimeoutMs` must not overflow the instant (as the
    // owner's view waiters cap theirs).
    let exits = Exits {
        deadline: deadline.map(|deadline| {
            now.checked_add(deadline)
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

/// The settle deadline of a request from a client that names none.
fn default_settle_ms() -> u64 {
    u64::try_from(super::SETTLE_TIMEOUT.as_millis()).unwrap_or(u64::MAX)
}
