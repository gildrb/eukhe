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
use crate::orchestration::autonomous::read_doc;
use crate::session::memory::{AppendKey, CLOSE_TIMEOUT, RETRY};

const SCAN_PAGE_SIZE: usize = 256;

enum Command {
  OpenSession,
  Wake,
  Retry,
  Follow(ConversationId),
  Flush(oneshot::Sender<SessionResult<()>>),
  Stop(oneshot::Sender<()>),
}

#[derive(Clone)]
pub(super) struct LoggerLink {
  commands: mpsc::UnboundedSender<Command>,
  wake_pending: Arc<AtomicBool>,
}

impl LoggerLink {
  pub(super) fn wake(&self) {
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
    await_with_context(answer, cx)
      .await
      .map_err(SessionError::Aborted)?
      .map_err(|_| stopped())?
  }
}

fn stopped() -> SessionError {
  SessionError::error("the chat logger has stopped")
}

pub(crate) struct LoggerHandle {
  chat: Arc<OptChat>,
  link: LoggerLink,
  task: JoinHandle<()>,
  subscriptions: Vec<Unsubscribe>,
}

impl LoggerHandle {
  pub(crate) fn stop(self) -> BoxFuture<'static, ()> {
    async move {
      for subscription in &self.subscriptions {
        subscription.unsubscribe();
      }
      let (done, stopped) = oneshot::channel();
      if self.link.commands.send(Command::Stop(done)).is_ok() {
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

async fn bind_session(
  chat: &OptChat,
  harness: &Harness,
  conversation: ConversationId,
  cx: &Context,
) -> SessionResult<()> {
  use sha2::Digest as _;
  let storage = chat
    .storage_dir
    .as_deref()
    .map(std::fs::canonicalize)
    .transpose()
    .map_err(SessionError::other)?;
  let identity = storage
    .as_deref()
    .map_or(chat.session_id.as_bytes(), |dir| {
      dir.as_os_str().as_encoded_bytes()
    });
  let owner = format!("{:x}/{conversation}/", sha2::Sha256::digest(identity));
  let logged = read_doc(harness, &LOGGED_DOC, conversation, cx).await?;
  // A fork can carry a cursor from its parent, but never its parent's chat projection.
  let (thread, previous) = match logged {
    Some(LoggedState {
      thread: Some(thread),
      lines,
      ..
    }) if thread.starts_with(&owner) => (thread, Some(lines)),
    _ => (format!("{owner}{}", uuid::Uuid::now_v7()), None),
  };
  chat
    .memory
    .bind(conversation, &thread)
    .await
    .map_err(|error| memory_error(&error))?;
  if let Some(lines) = previous {
    let status = chat
      .memory
      .status()
      .await
      .map_err(|error| memory_error(&error))?;
    if status.messages >= lines {
      return Ok(());
    }
  }
  commit_cursor(
    harness,
    conversation,
    LoggedState {
      thread: Some(thread),
      ..LoggedState::default()
    },
    cx,
  )
  .await
}

pub(super) async fn start(chat: Arc<OptChat>, harness: Harness) -> SessionResult<LoggerHandle> {
  let cx = BACKGROUND_CONTEXT.clone();
  let mut followed = BTreeSet::new();
  let roots = if chat.memory.is_session() {
    let main = crate::storage::main_conversation_id(&harness, &cx).await?;
    bind_session(&chat, &harness, main, &cx).await?;
    followed.insert(main);
    Vec::new()
  } else {
    root_conversations(&harness, &cx).await?
  };
  for conversation in roots {
    if harness
      .snapshot(&LOGGED_DOC, conversation, &cx)
      .await?
      .is_none()
    {
      let through = newest_entry(&harness, conversation, &cx).await?;
      commit_cursor(
        &harness,
        conversation,
        LoggedState {
          through,
          ..LoggedState::default()
        },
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
  if chat.memory.is_session() {
    let _ = link.commands.send(Command::OpenSession);
  }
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
    opening_cursor: None,
    dirty: false,
    cx,
  };
  let task = tokio::spawn(logger.run(receiver, Arc::clone(&link.wake_pending)));
  chat.set_link(Some(link.clone()));
  if !chat.memory.is_session() {
    link.wake();
  }
  Ok(LoggerHandle {
    chat,
    link,
    task,
    subscriptions: vec![commits, close],
  })
}

fn wakes(change: &CommitChange) -> bool {
  match change {
    CommitChange::Entry(_) | CommitChange::Conversation(_) => true,
    CommitChange::Document(DocumentCommitChange::Document { record, .. }) => {
      record.kind == LIVE_DOC.definition().kind
        || record.kind == CALL_DOC.definition().kind
        || record.kind == crate::storage::SESSION_DOC.definition().kind
    }
    CommitChange::Document(DocumentCommitChange::Copy { .. })
    | CommitChange::Task(_)
    | CommitChange::Submission(_) => false,
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PassMode {
  Opening,
  Normal,
  Closing,
}

struct Logger {
  chat: Arc<OptChat>,
  harness: Harness,
  followed: BTreeSet<ConversationId>,
  opening_cursor: Option<(ConversationId, LoggedState)>,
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
      let first = if let Some(at) = retry_at {
        tokio::select! {
            command = receiver.recv() => command,
            () = tokio::time::sleep_until(at) => Some(Command::Retry),
        }
      } else {
        receiver.recv().await
      };
      let Some(first) = first else {
        break;
      };
      let mut waiter = None;
      let mut mode = PassMode::Normal;
      let mut next = Some(first);
      while let Some(command) = next {
        match command {
          Command::OpenSession => {
            mode = PassMode::Opening;
            break;
          }
          Command::Wake => {
            wake_pending.store(false, Ordering::Release);
            break;
          }
          Command::Retry => break,
          Command::Follow(conversation) => {
            if !self.chat.memory.is_session() {
              self.followed.insert(conversation);
            }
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
      let passed = self.pass(mode).await;
      retry_at = match &passed {
        Ok(()) => None,
        Err(error) => {
          tracing::warn!(target: "chat_memory", "cannot log to the chat: {error}");
          Some(tokio::time::Instant::now() + RETRY)
        }
      };
      if let Some(waiter) = waiter {
        let _ = waiter.send(passed);
      }
    }
    self.close().await;
  }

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
    self.chat.memory.unbind_session();
  }

  async fn pass(&mut self, mode: PassMode) -> SessionResult<()> {
    if let Some((id, state)) = &self.opening_cursor {
      commit_cursor(&self.harness, *id, state.clone(), &self.cx).await?;
      self.opening_cursor = None;
    }
    if self.chat.memory.is_session() {
      let main = crate::storage::main_conversation_id(&self.harness, &self.cx).await?;
      if !self.followed.contains(&main) {
        bind_session(&self.chat, &self.harness, main, &self.cx).await?;
        self.followed.clear();
        self.followed.insert(main);
      }
    }
    let followed: Vec<ConversationId> = self.followed.iter().copied().collect();
    loop {
      for &conversation in &followed {
        self.log_conversation(conversation, mode).await?;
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

  async fn log_conversation(
    &mut self,
    conversation: ConversationId,
    mode: PassMode,
  ) -> SessionResult<()> {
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
          Some(call)
            if call.run_key.as_deref() == Some(key.as_str())
              && call.thread.as_ref() == Some(&self.chat.pin_thread(conversation)?) =>
          {
            None
          }
          Some(_) | None => run_start(&self.harness, &run, &self.cx).await?,
        }
      }
      None => None,
    };
    let max = if let Some(gate) = gate {
      EntryId::from_number(tail.get().min(gate.get() - 1))
    } else {
      tail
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
          thread: logged.thread,
          through: Some(through),
          lines: logged.lines + line_count as u64,
        };
        if mode == PassMode::Opening {
          self.opening_cursor = Some((conversation, logged.clone()));
        } else {
          commit_cursor(&self.harness, conversation, logged.clone(), &self.cx).await?;
        }
      }
      {
        let Some(next) = next else {
          return Ok(());
        };
        cursor = Some(next);
      }
    }
  }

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
    if let Some((id, state)) = &self.opening_cursor {
      if *id == conversation {
        return Ok(state.clone());
      }
    }
    Ok(
      read_doc(&self.harness, &LOGGED_DOC, conversation, &self.cx)
        .await?
        .unwrap_or_default(),
    )
  }
}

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
    {
      let Some(next) = page.next else {
        return Ok(roots);
      };
      cursor = Some(next);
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
        write(&draft, &state, &["through", "thread"])
      },
      cx,
    )
    .await
}

#[cfg(test)]
#[path = "logger_tests.rs"]
mod tests;
