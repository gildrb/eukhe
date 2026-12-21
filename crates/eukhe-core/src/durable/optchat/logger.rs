//! The post-commit chat logger of a root session (§1, §6). It follows the
//! committed entries of the session's root conversations and appends what
//! each adds to the chat log, in commit order:
//!
//! - Idempotent across crashes: line `n` of a conversation is appended with
//!   the key `(session/conversation, n)` (the chat owner answers a key it
//!   holds without writing), and the cursor `eukhe.optchat.logged {through,
//!   lines}` is committed after each batch. A crash between the append and
//!   the cursor re-sends the batch with the same keys.
//! - A run's own entries wait until its call has pinned its view or taken
//!   the pinned one over: a view rendered for the run covers everything
//!   before the run and nothing of it (§6). A call waits for the entries
//!   the log may hold ([`OptChat::flush`]) before rendering.
//! - Every append happens under the chat's root-turn lease. When every root
//!   conversation of the session is idle and logged, the chat is persisted
//!   (git) and the lease goes back to the owner; also when the session
//!   closes.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eukhe_chord::context::{await_with_context, Context, BACKGROUND_CONTEXT};
use eukhe_durable::harness::{Harness, LIVE_DOC};
use eukhe_durable::session::{SessionError, SessionResult, Unsubscribe};
use eukhe_durable::types::{
  CommitChange, CommitPublication, ConversationId, ConversationQuery, Cursor, DocumentCommitChange,
  EntryId, EntryQuery, EntryRecord, ScanOrder,
};
use futures::future::BoxFuture;
use futures::FutureExt;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use super::docs::{write, LoggedState, CALL_DOC, LOGGED_DOC};
use super::lines::entry_lines;
use super::request::{live_run, run_key, run_start};
use super::tools::memory_error;
use super::{pinned_call, OptChat};
use crate::durable::autonomous::read_doc;
use crate::memory::{AppendKey, CLOSE_TIMEOUT, RETRY};

const SCAN_PAGE_SIZE: usize = 256;

enum Command {
  /// Look at the committed state again.
  Wake,
  /// The local retry timer fired; no queued Wake is consumed.
  Retry,
  /// A root conversation was created.
  Follow(ConversationId),
  /// Reply once every root conversation's eligible entries are logged.
  Flush(oneshot::Sender<SessionResult<()>>),
  /// Log what is held under a lease this session already has, give the
  /// lease back, and stop.
  Stop(oneshot::Sender<()>),
}

/// A cheap handle on the running logger.
#[derive(Clone)]
pub(super) struct LoggerLink {
  commands: mpsc::UnboundedSender<Command>,
  wake_pending: Arc<AtomicBool>,
}

impl LoggerLink {
  pub(super) fn wake(&self) {
    // Only Wake is redundant; Follow/Flush/Stop keep their channel order.
    // Clearing on dequeue permits another wake during the ensuing pass.
    if !self.wake_pending.swap(true, Ordering::AcqRel) {
      let _ = self.commands.send(Command::Wake);
    }
  }

  pub(super) async fn flush(&self, cx: &Context) -> SessionResult<()> {
    let (reply, answer) = oneshot::channel();
    self
      .commands
      .send(Command::Flush(reply))
      .map_err(|_| stopped())?;
    // The logger owns admitted appends; only this receipt is cancellable.
    await_with_context(answer, cx)
      .await
      .map_err(SessionError::Aborted)?
      .map_err(|_| stopped())?
  }
}

fn stopped() -> SessionError {
  SessionError::error("the chat logger has stopped")
}

/// The running logger: stop it before the Harness closes.
pub(crate) struct LoggerHandle {
  chat: Arc<OptChat>,
  link: LoggerLink,
  task: JoinHandle<()>,
  subscriptions: Vec<Unsubscribe>,
}

impl LoggerHandle {
  /// Stop following commits, log what this session's held lease allows,
  /// and give the lease back.
  pub(crate) fn stop(self) -> BoxFuture<'static, ()> {
    async move {
      for subscription in &self.subscriptions {
        subscription.unsubscribe();
      }
      let (done, stopped) = oneshot::channel();
      if self.link.commands.send(Command::Stop(done)).is_ok() {
        // A logger that already ended has released its lease.
        let _ = stopped.await;
      }
      if let Err(error) = self.task.await {
        tracing::warn!(target: "chat_memory", "the chat logger task failed: {error}");
      }
      self.chat.set_link(None);
    }
    .boxed()
  }
}

/// Start the logger: follow the session's root conversations from their
/// cursors (a root conversation without one starts at its newest entry: its
/// history predates the chat memory), then every commit.
pub(super) async fn start(chat: Arc<OptChat>, harness: Harness) -> SessionResult<LoggerHandle> {
  let cx = BACKGROUND_CONTEXT.clone();
  let mut followed = BTreeSet::new();
  for conversation in root_conversations(&harness, &cx).await? {
    if harness
      .snapshot(&LOGGED_DOC, conversation, &cx)
      .await?
      .is_none()
    {
      let through = newest_entry(&harness, conversation, &cx).await?;
      commit_cursor(
        &harness,
        conversation,
        LoggedState { through, lines: 0 },
        &cx,
      )
      .await?;
    }
    followed.insert(conversation);
  }
  let (commands, receiver) = mpsc::unbounded_channel();
  let link = LoggerLink {
    commands,
    wake_pending: Arc::new(AtomicBool::new(false)),
  };
  let listener_link = link.clone();
  let commits = harness.subscribe_commits(Arc::new(
    move |publication: &CommitPublication, _cx: &Context| {
      for change in &publication.changes {
        if let CommitChange::Conversation(record) = change {
          if record.owner.is_none() {
            let _ = listener_link.commands.send(Command::Follow(record.id));
          }
        }
      }
      if publication.changes.iter().any(wakes) {
        listener_link.wake();
      }
    },
  ))?;
  let close_link = link.clone();
  let close = harness.subscribe_close(Arc::new(move || {
    let (done, _ignored) = oneshot::channel();
    let _ = close_link.commands.send(Command::Stop(done));
  }))?;
  let logger = Logger {
    chat: Arc::clone(&chat),
    harness,
    followed,
    dirty: false,
    cx,
  };
  let task = tokio::spawn(logger.run(receiver, Arc::clone(&link.wake_pending)));
  chat.set_link(Some(link.clone()));
  link.wake();
  Ok(LoggerHandle {
    chat,
    link,
    task,
    subscriptions: vec![commits, close],
  })
}

/// Whether a committed change can give the logger work: an entry, a run
/// starting or ending, a call pinning its view, a new conversation.
fn wakes(change: &CommitChange) -> bool {
  match change {
    CommitChange::Entry(_) | CommitChange::Conversation(_) => true,
    CommitChange::Document(DocumentCommitChange::Document { record, .. }) => {
      record.kind == LIVE_DOC.definition().kind || record.kind == CALL_DOC.definition().kind
    }
    CommitChange::Document(DocumentCommitChange::Copy { .. })
    | CommitChange::Task(_)
    | CommitChange::Submission(_) => false,
  }
}

/// How far a pass goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PassMode {
  /// Keep passing until every followed conversation is idle and logged.
  Normal,
  /// Closing: one pass, then stop.
  Closing,
}

struct Logger {
  chat: Arc<OptChat>,
  harness: Harness,
  followed: BTreeSet<ConversationId>,
  /// Lines appended since the chat was last persisted.
  dirty: bool,
  cx: Context,
}

impl Logger {
  async fn run(
    mut self,
    mut receiver: mpsc::UnboundedReceiver<Command>,
    wake_pending: Arc<AtomicBool>,
  ) {
    let mut retry_at: Option<tokio::time::Instant> = None;
    loop {
      let first = match retry_at {
        Some(at) => tokio::select! {
            command = receiver.recv() => command,
            () = tokio::time::sleep_until(at) => Some(Command::Retry),
        },
        None => receiver.recv().await,
      };
      let Some(first) = first else {
        break;
      };
      let mut waiter = None;
      let mut next = Some(first);
      while let Some(command) = next {
        match command {
          Command::Wake => {
            wake_pending.store(false, Ordering::Release);
            break;
          }
          Command::Retry => break,
          Command::Follow(conversation) => {
            self.followed.insert(conversation);
          }
          Command::Flush(reply) => {
            waiter = Some(reply);
            break;
          }
          Command::Stop(done) => {
            self.close().await;
            let _ = done.send(());
            return;
          }
        }
        next = receiver.try_recv().ok();
      }
      let passed = self.pass(PassMode::Normal).await;
      retry_at = match &passed {
        Ok(()) => None,
        Err(error) => {
          tracing::warn!(target: "chat_memory", "cannot log to the chat: {error}");
          Some(tokio::time::Instant::now() + RETRY)
        }
      };
      if let Some(waiter) = waiter {
        // The asking call may have been aborted meanwhile.
        let _ = waiter.send(passed);
      }
    }
    self.close().await;
  }

  /// Let the compactor calls already running finish (none starts from
  /// here: stopped, the next process would send them again), log what
  /// there is to log, persist, and stop.
  async fn close(&mut self) {
    if let Err(error) = self.chat.memory.finish_calls(CLOSE_TIMEOUT).await {
      tracing::warn!(target: "chat_memory", "cannot finish the chat's summaries at close: {error:#}");
    }
    if let Err(error) = self.pass(PassMode::Closing).await {
      tracing::warn!(target: "chat_memory", "cannot log to the chat at close: {error}");
    }
    if self.dirty {
      if let Err(error) = self.chat.memory.persist().await {
        tracing::warn!(target: "chat_memory", "cannot persist the chat: {error:#}");
      }
      self.dirty = false;
    }
  }

  /// Log every followed conversation up to what its run holds back; then,
  /// when every root conversation is idle and logged, persist.
  async fn pass(&mut self, mode: PassMode) -> SessionResult<()> {
    let followed: Vec<ConversationId> = self.followed.iter().copied().collect();
    loop {
      for &conversation in &followed {
        self.log_conversation(conversation).await?;
      }
      if mode == PassMode::Closing {
        return Ok(());
      }
      for &conversation in &followed {
        if live_run(&self.harness, conversation, &self.cx)
          .await?
          .is_some()
        {
          return Ok(());
        }
      }
      if self.pending().await? {
        // An entry landed after this pass looked: log it.
        continue;
      }
      if self.dirty {
        self
          .chat
          .memory
          .persist()
          .await
          .map_err(|error| memory_error(&error))?;
        self.dirty = false;
      }
      return Ok(());
    }
  }

  /// Capture the newest entry before reading the run gate. An entry committed
  /// with a run's start is therefore always bounded by that run, even if a new
  /// run starts while the eligible pages are being appended.
  async fn log_conversation(&mut self, conversation: ConversationId) -> SessionResult<()> {
    let mut logged = self.cursor(conversation).await?;
    let Some(tail) = newest_entry(&self.harness, conversation, &self.cx).await? else {
      return Ok(());
    };
    if logged.through.is_some_and(|through| through >= tail) {
      return Ok(());
    }
    let gate = match live_run(&self.harness, conversation, &self.cx).await? {
      Some(run) => {
        let key = run_key(&run);
        match pinned_call(&self.harness, conversation, &self.cx).await? {
          Some(call) if call.run_key.as_deref() == Some(key.as_str()) => None,
          Some(_) | None => run_start(&self.harness, &run, &self.cx).await?,
        }
      }
      None => None,
    };
    let max = match gate {
      Some(gate) => EntryId::from_number(tail.get().min(gate.get() - 1)),
      None => tail,
    };
    if logged.through.is_some_and(|through| through >= max) || max.get() == 0 {
      return Ok(());
    }
    let query = EntryQuery {
      conversation_id: conversation,
      min_entry_id: logged
        .through
        .map(|through| EntryId::from_number(through.get() + 1)),
      max_entry_id: Some(max),
      order: Some(ScanOrder::Ascending),
    };
    let scope = format!("{}/{conversation}", self.chat.session_id);
    let mut cursor = None;
    loop {
      let (entries, next) =
        scan_page(&self.harness, query, SCAN_PAGE_SIZE, cursor, &self.cx).await?;
      if let Some(last) = entries.last() {
        let through = last.id;
        let lines = entry_lines(&entries)?;
        let line_count = lines.len();
        if !lines.is_empty() {
          for (seq, line) in (logged.lines..).zip(lines) {
            let key = AppendKey {
              scope: scope.clone(),
              seq,
            };
            self
              .chat
              .memory
              .append_keyed(line.kind, &line.text, line.images, key)
              .await
              .map_err(|error| memory_error(&error))?;
          }
          self.dirty = true;
        }
        logged = LoggedState {
          through: Some(through),
          lines: logged.lines + line_count as u64,
        };
        commit_cursor(&self.harness, conversation, logged.clone(), &self.cx).await?;
      }
      match next {
        Some(next) => cursor = Some(next),
        None => return Ok(()),
      }
    }
  }

  /// Whether any followed conversation has an entry after its cursor.
  async fn pending(&self) -> SessionResult<bool> {
    for &conversation in &self.followed {
      let cursor = self.cursor(conversation).await?;
      let query = EntryQuery {
        conversation_id: conversation,
        min_entry_id: cursor
          .through
          .map(|through| EntryId::from_number(through.get() + 1)),
        max_entry_id: None,
        order: None,
      };
      if !scan_page(&self.harness, query, 1, None, &self.cx)
        .await?
        .0
        .is_empty()
      {
        return Ok(true);
      }
    }
    Ok(false)
  }

  async fn cursor(&self, conversation: ConversationId) -> SessionResult<LoggedState> {
    // A root created after the logger started has no cursor: all of it is new.
    Ok(
      read_doc(&self.harness, &LOGGED_DOC, conversation, &self.cx)
        .await?
        .unwrap_or_default(),
    )
  }
}

/// One page of a conversation's visible entries, newest first.
async fn scan_page(
  harness: &Harness,
  query: EntryQuery,
  limit: usize,
  cursor: Option<Cursor>,
  cx: &Context,
) -> SessionResult<(Vec<EntryRecord>, Option<Cursor>)> {
  let storage = Arc::clone(harness.storage());
  let line_cx = cx.clone();
  let page = harness
    .read_on_line(async move {
      Ok(
        storage
          .scan_entries(&query, limit, cursor.as_ref(), &line_cx)
          .await?,
      )
    })
    .await?;
  Ok((page.items, page.next))
}

async fn newest_entry(
  harness: &Harness,
  conversation: ConversationId,
  cx: &Context,
) -> SessionResult<Option<EntryId>> {
  let (items, _) = scan_page(harness, EntryQuery::new(conversation), 1, None, cx).await?;
  Ok(items.first().map(|entry| entry.id))
}

/// The conversations no task owns.
async fn root_conversations(harness: &Harness, cx: &Context) -> SessionResult<Vec<ConversationId>> {
  let mut roots = Vec::new();
  let mut cursor: Option<Cursor> = None;
  loop {
    let storage = Arc::clone(harness.storage());
    let line_cx = cx.clone();
    let after = cursor.take();
    let page = harness
      .read_on_line(async move {
        Ok(
          storage
            .scan_conversations(
              &ConversationQuery::default(),
              SCAN_PAGE_SIZE,
              after.as_ref(),
              &line_cx,
            )
            .await?,
        )
      })
      .await?;
    roots.extend(
      page
        .items
        .iter()
        .filter(|record| record.owner.is_none())
        .map(|record| record.id),
    );
    match page.next {
      Some(next) => cursor = Some(next),
      None => return Ok(roots),
    }
  }
}

async fn commit_cursor(
  harness: &Harness,
  conversation: ConversationId,
  state: LoggedState,
  cx: &Context,
) -> SessionResult<()> {
  harness
    .commit(
      move |tx| async move {
        let draft = tx.doc(&LOGGED_DOC, conversation).await?;
        write(&draft, &state, &["through"])
      },
      cx,
    )
    .await
}

#[cfg(test)]
mod tests {
  use super::*;

  #[tokio::test]
  async fn a_thousand_wakes_keep_one_notification_and_preserve_ordered_controls() {
    let (commands, mut receiver) = mpsc::unbounded_channel();
    let link = LoggerLink {
      commands,
      wake_pending: Arc::new(AtomicBool::new(false)),
    };
    for _ in 0..1_000 {
      link.wake();
    }
    let conversation = ConversationId::from_number(7);
    assert!(link.commands.send(Command::Follow(conversation)).is_ok());
    let (reply, _answer) = oneshot::channel();
    assert!(link.commands.send(Command::Flush(reply)).is_ok());
    let (done, _stopped) = oneshot::channel();
    assert!(link.commands.send(Command::Stop(done)).is_ok());
    assert_eq!(receiver.len(), 4, "only Wake may be coalesced");
    assert!(matches!(receiver.recv().await, Some(Command::Wake)));
    assert!(matches!(receiver.recv().await, Some(Command::Follow(id)) if id == conversation));
    assert!(matches!(receiver.recv().await, Some(Command::Flush(_))));
    assert!(matches!(receiver.recv().await, Some(Command::Stop(_))));
  }
}
