use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, SystemTime};

use eukhe_bend::rules::compactor::{self, Pend};
use eukhe_bend::rules::optchat::Demand;
use eukhe_types::daemon::{MemoryLine, MemoryUpdate};
use eukhe_types::pi_ai::ImageContent;
use tokio::sync::oneshot;

use super::owner::Command;
use super::prefix_gate::{prefix_key, PrefixGate};
use super::{ImportItem, MemoryStatus, Outcome, RenderedView, Reply, Request, Summarizer, Zoomed};
use crate::session::memory::chat::{Batch, Budgets, Chat, Step};
use crate::session::memory::compactor::{build_line, NodeRequest, ResponseStarted};
use crate::session::memory::prompts::{compress_task, merge_task};
use crate::session::memory::saved;
use crate::session::memory::store::{
  note_scope, optional, LoadMode, MessageRecord, NodeRecord, ScopeMark, Store,
};
use crate::session::memory::view::{render_with, write_line, Part};
use crate::session::memory::{cut, labeled, AppendKey, Kind, FAILURES, NODE, RETRY, VIEW_CEILING};

const DEDUPE_WINDOW: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Quiescence {
  #[default]
  Working,
  Announced,
}

pub(super) struct Actor {
  dir: PathBuf,
  chat: Chat,
  store: Store,
  summarizer: Arc<dyn Summarizer>,
  runtime: tokio::runtime::Handle,
  commands: mpsc::Sender<Command>,
  view_waiters: BTreeMap<(Instant, u64), Waiter>,
  due: u64,
  next_waiter: u64,
  scopes: HashMap<String, ScopeMark>,
  failures: HashMap<Part, Failure>,
  waiting: HashMap<Part, Retry>,
  builds: HashMap<Part, (u64, tokio::task::AbortHandle)>,
  next_build: u64,
  subscribers: Vec<tokio::sync::mpsc::UnboundedSender<MemoryUpdate>>,
  built_lines: Vec<MemoryLine>,
  quiescence: Quiescence,
  saved_messages: u64,
  save_error: Option<String>,
  gate: PrefixGate,
  persistence: Persistence,
  calls: Calls,
  closers: Vec<(Instant, oneshot::Sender<Outcome>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Calls {
  Start,
  Closing,
}

#[derive(Default)]
enum Persistence {
  #[default]
  Idle,
  Failed,
  Running(Warning),
  Again(Warning),
}

enum Warning {
  New,
  Reported,
}

impl Persistence {
  fn requested(self) -> Self {
    match self {
      Self::Idle => Self::Running(Warning::New),
      Self::Failed => Self::Running(Warning::Reported),
      Self::Running(warning) | Self::Again(warning) => Self::Again(warning),
    }
  }

  fn finished(self, result: Result<(), MemoryCommitError>) -> Self {
    match (self, result) {
      (Self::Again(_), Ok(())) => Self::Running(Warning::New),
      (Self::Running(_), Ok(())) => Self::Idle,
      (Self::Running(warning) | Self::Again(warning), Err(error)) => {
        if matches!(warning, Warning::New) {
          tracing::warn!(target: "chat_memory", "cannot commit the chat: {error}");
        }
        Self::Failed
      }
      (idle @ (Self::Idle | Self::Failed), _) => idle,
    }
  }
}

enum Retry {
  Turn(tokio::task::AbortHandle),
  Background(tokio::task::AbortHandle),
  Ready,
}

impl Drop for Retry {
  fn drop(&mut self) {
    match self {
      Self::Turn(task) | Self::Background(task) => task.abort(),
      Self::Ready => {}
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Failure {
  pend: Pend,
  error: String,
  generation: u64,
}

struct Waiter {
  end: u64,
  reply: oneshot::Sender<Outcome>,
}

enum Lost {
  Call { input: String },
  Disk,
}

enum Prepared {
  Built,
  Model(NodeRequest),
}

impl Actor {
  pub(super) fn load(
    dir: &Path,
    summarizer: Arc<dyn Summarizer>,
    runtime: tokio::runtime::Handle,
    commands: mpsc::Sender<Command>,
  ) -> anyhow::Result<Actor> {
    let (mut store, mut loaded, saved_view) = saved::open(dir, LoadMode::Repair)?;
    let mut problems = std::mem::take(&mut loaded.problems);
    let scopes = std::mem::take(&mut loaded.scopes);
    let (chat, unlogged) = Chat::from_loaded(
      Budgets::default(),
      loaded,
      saved_view.clone(),
      &mut problems,
    );
    if !unlogged.is_empty() {
      let day = local_date()?;
      for record in &unlogged {
        store.append_merge(record, &day)?;
      }
    }
    if saved_view.as_deref() != Some(chat.view().parts()) {
      saved::save_view(dir, chat.view().parts())?;
    }
    for problem in problems {
      tracing::warn!(target: "chat_memory", "{problem}");
    }
    let mut actor = Actor {
      dir: dir.to_path_buf(),
      saved_messages: chat.total(),
      chat,
      store,
      summarizer,
      runtime,
      commands,
      view_waiters: BTreeMap::new(),
      due: 0,
      next_waiter: 0,
      scopes,
      failures: HashMap::new(),
      waiting: HashMap::new(),
      builds: HashMap::new(),
      next_build: 0,
      subscribers: Vec::new(),
      built_lines: Vec::new(),
      quiescence: Quiescence::Working,
      save_error: None,
      gate: PrefixGate::default(),
      persistence: Persistence::Idle,
      calls: Calls::Start,
      closers: Vec::new(),
    };
    actor.pump();
    Ok(actor)
  }

  pub(super) fn run(mut self, receiver: &mpsc::Receiver<Command>) {
    loop {
      let turn = self
        .view_waiters
        .keys()
        .next()
        .map(|(deadline, _)| *deadline);
      let close = self.closers.iter().map(|(deadline, _)| *deadline).min();
      let next = if let Some(deadline) = turn.into_iter().chain(close).min() {
        receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()))
      } else {
        receiver
          .recv()
          .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
      };
      match next {
        Ok(Command::Request { request, reply }) => self.handle(request, reply),
        Ok(Command::Subscribe { sender }) => self.subscribers.push(sender),
        Ok(Command::Started { part, build }) => {
          if self.current(part, build) {
            self.wake_prefix_waiters(part, true);
          }
        }
        Ok(Command::Built {
          part,
          build,
          result,
          input,
        }) => {
          if self.current(part, build) {
            self.built(part, result, input);
          }
        }
        Ok(Command::Retry { part, generation }) => {
          let current = self
            .failures
            .get(&part)
            .is_some_and(|failure| failure.generation == generation);
          if current && self.waiting.remove(&part).is_some() {
            if self.turn_waits() {
              self.chat.release(part);
              self.pump();
            } else {
              self.waiting.insert(part, Retry::Ready);
              self.announce_if_quiet();
            }
          }
        }
        Ok(Command::Persisted(result)) => {
          let next = std::mem::take(&mut self.persistence).finished(result);
          self.persist(next);
        }
        Ok(Command::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
          self.save_view();
          return;
        }
        Err(mpsc::RecvTimeoutError::Timeout) => self.expire_waiters(),
      }
      self.answer_closers();
    }
  }

  fn handle(&mut self, request: Request, reply: oneshot::Sender<Outcome>) {
    let outcome = match request {
      Request::SettledRender {
        within_ms,
        verbatim,
      } => {
        self.add_view_waiter(reply, Duration::from_millis(within_ms), verbatim);
        return;
      }
      Request::Close { within_ms } => {
        self.close(reply, Duration::from_millis(within_ms));
        return;
      }
      Request::Append {
        kind,
        text,
        date,
        dedupe,
        key,
        images,
      } => {
        if let Some(mark) = key.as_ref().and_then(|key| {
          self
            .scopes
            .get(&key.scope)
            .filter(|mark| key.seq <= mark.seq)
        }) {
          Ok(Reply::AlreadyAppended { id: mark.id })
        } else {
          self
            .append(kind, text, &images, date, dedupe, key)
            .map(|id| Reply::Appended { id })
        }
      }
      Request::Import { items } => self.import(items),
      Request::Render => {
        let view = RenderedView {
          messages: self.chat.total(),
          text: self.chat.render(),
        };
        self.publish(&MemoryUpdate::Retrieved {
          messages: view.messages,
          view_bytes: self.chat.view().size() as u64,
        });
        Ok(Reply::Rendered { view })
      }
      Request::Zoom { id, count } => self.zoom(id, count).map(|zoomed| Reply::Zoomed { zoomed }),
      Request::Date { id } => Ok(Reply::Text {
        text: if let Some(meta) = self.chat.message(id) {
          display_date(&meta.date)
        } else {
          format!("No message {id}.")
        },
      }),
      Request::Tree { node } => crate::session::memory::tree::level(&self.chat, &self.store, node)
        .map(|level| Reply::Tree { level }),
      Request::Status => Ok(Reply::Status {
        status: self.status(),
      }),
      Request::Persist => {
        self.save_view();
        let next = std::mem::take(&mut self.persistence).requested();
        self.persist(next);
        Ok(Reply::Persisting)
      }
      Request::Parts => Ok(Reply::Parts {
        parts: self
          .chat
          .view()
          .parts()
          .iter()
          .map(|part| (part.l, part.i))
          .collect(),
      }),
      Request::Subscribe => Err(anyhow::anyhow!(
        "a subscription needs a connection of its own"
      )),
    };
    let _ = reply.send(outcome.into());
  }

  fn append(
    &mut self,
    kind: Kind,
    text: String,
    images: &[ImageContent],
    date: String,
    dedupe: bool,
    key: Option<AppendKey>,
  ) -> anyhow::Result<u64> {
    if dedupe {
      for (id, meta) in self
        .chat
        .messages()
        .iter()
        .enumerate()
        .rev()
        .take(DEDUPE_WINDOW)
      {
        if (meta.kind, meta.date.as_str()) == (kind, date.as_str()) {
          let record = self.store.read_message(meta)?;
          if record.text == text {
            return Ok(id as u64);
          }
        }
      }
    }
    let (id, batch) = self.write_message(kind, text, images, date, key)?;
    if batch.is_some_and(|batch| !batch.merged.is_empty()) {
      self.save_view();
    }
    self.after_append();
    Ok(id)
  }

  fn write_message(
    &mut self,
    kind: Kind,
    text: String,
    images: &[ImageContent],
    date: String,
    key: Option<AppendKey>,
  ) -> anyhow::Result<(u64, Option<Batch>)> {
    let day = local_date()?;
    let i = self.chat.total();
    saved::save_images(&self.dir, i, images)?;
    let record = MessageRecord {
      i,
      kind,
      size: MessageRecord::labeled_size(kind, &text),
      text,
      date,
      key,
    };
    let meta = self.store.append_message(&record, &day)?;
    note_scope(&mut self.scopes, record.key, i);
    let (id, batch) = self.chat.push_message(meta);
    if let Some(batch) = &batch {
      self.store.append_merge(&batch.record(), &day)?;
      if !batch.merged.is_empty() {
        self.publish_batch(batch);
      }
    }
    Ok((id, batch))
  }

  fn import(&mut self, items: Vec<ImportItem>) -> anyhow::Result<Reply> {
    let first = self.chat.total();
    let count = items.len() as u64;
    for item in items {
      self.write_message(item.kind, item.text, &[], item.date, None)?;
    }
    self.save_view();
    self.after_append();
    Ok(Reply::Imported { first, count })
  }

  fn after_append(&mut self) {
    self.retry_failed();
    self.pump();
  }

  fn save_view(&mut self) {
    if self.chat.total() == self.saved_messages {
      return;
    }
    if let Err(error) = saved::save_view(&self.dir, self.chat.view().parts()) {
      let error = format!("cannot save {}: {error}", saved::VIEW_FILE);
      if self.save_error.as_deref() != Some(error.as_str()) {
        tracing::warn!(target: "chat_memory", "{error}");
      }
      self.save_error = Some(error);
    } else {
      self.saved_messages = self.chat.total();
      self.save_error = None;
    }
  }

  fn retry_failed(&mut self) {
    self.waiting.drain().for_each(|(part, _)| {
      if let Some(failure) = self.failures.get_mut(&part) {
        failure.generation += 1;
      }
      self.chat.release(part);
    });
  }

  fn zoom(&self, id: u64, count: u64) -> anyhow::Result<Zoomed> {
    let Some(part) = Part::at(id, count, self.chat.total()) else {
      return Ok(Zoomed {
        text: format!("No line {id}+{count}."),
        images: Vec::new(),
      });
    };
    if part.l == 0 {
      let (_, record) = self.store.read_indexed(&self.chat, id)?;
      return Ok(Zoomed {
        text: format!("{id}+0|{}: {}", record.kind, record.text),
        images: saved::load_images(&self.dir, id)?,
      });
    }
    let mut text = String::new();
    for child in part.children() {
      write_line(&mut text, child, self.chat.nodes(), NODE, &|id| {
        self.excerpt(id)
      })?;
    }
    text.pop();
    Ok(Zoomed {
      text,
      images: Vec::new(),
    })
  }

  fn excerpt(&self, id: u64) -> anyhow::Result<String> {
    let (_, record) = self.store.read_indexed(&self.chat, id)?;
    Ok(labeled(record.kind, cut(&record.text)))
  }

  fn running(&self) -> usize {
    let active_retries = self
      .waiting
      .values()
      .filter(|retry| matches!(retry, Retry::Turn(_) | Retry::Background(_)))
      .count();
    self.builds.len() + active_retries
  }

  fn status(&mut self) -> MemoryStatus {
    let running = self.running();
    debug_assert!(running <= self.chat.busy_count());
    let first = self.chat.first();
    MemoryStatus {
      messages: self.chat.total(),
      nodes: self.chat.nodes().len() as u64,
      view_lines: self.chat.view().parts().len() as u64,
      view_bytes: self.chat.view().size() as u64,
      unsummarized: self.chat.total() - first,
      running: running as u64,
      last_error: self.save_error.clone().or_else(|| {
        self
          .failures
          .values()
          .max_by_key(|failure| failure.generation)
          .map(|failure| failure.error.clone())
      }),
    }
  }

  fn publish(&mut self, update: &MemoryUpdate) {
    // Any update but the quiet one starts a new stretch to announce.
    self.quiescence = if matches!(update, MemoryUpdate::Quiesced) {
      Quiescence::Announced
    } else {
      Quiescence::Working
    };
    self
      .subscribers
      .retain(|subscriber| subscriber.send(update.clone()).is_ok());
  }

  fn publish_built(&mut self) {
    if self.built_lines.is_empty() {
      return;
    }
    let update = MemoryUpdate::Summarized {
      lines: std::mem::take(&mut self.built_lines),
      view_bytes: self.chat.view().size() as u64,
    };
    self.publish(&update);
  }

  fn publish_batch(&mut self, batch: &Batch) {
    self.publish_built();
    self.publish(&MemoryUpdate::Merged {
      pairs: batch.merged.len() as u64,
      before_bytes: batch.before as u64,
      after_bytes: batch.after as u64,
    });
  }

  fn pump(&mut self) {
    loop {
      let demand = if self.turn_waits() {
        Demand::Turn
      } else {
        Demand::Background
      };
      let mut built = false;
      // A closing session starts nothing: its process is about to go.
      let parts = if self.calls == Calls::Closing {
        Vec::new()
      } else {
        self.chat.candidates(demand, self.due)
      };
      for part in parts {
        match self.prepare(part) {
          Ok(Prepared::Built) => built = true,
          Ok(Prepared::Model(request)) => {
            self.chat.mark_busy(part);
            let key = prefix_key(&request);
            if let Some(request) = self.gate.admit(key, part, request) {
              self.spawn_build(part, request);
            }
          }
          Err(error) => self.failed(part, &error, Lost::Disk),
        }
      }
      if !built && !self.wake_view_waiters() {
        break;
      }
    }
    self.publish_built();
    self.announce_if_quiet();
  }

  fn announce_if_quiet(&mut self) {
    if self.quiescence == Quiescence::Working && self.running() == 0 {
      self.publish(&MemoryUpdate::Quiesced);
    }
  }

  fn spawn_build(&mut self, part: Part, request: NodeRequest) {
    self.quiescence = Quiescence::Working;
    let summarizer = Arc::clone(&self.summarizer);
    let commands = self.commands.clone();
    let build = self.next_build;
    self.next_build += 1;
    let task = self.runtime.spawn(async move {
      let result = {
        let (started, response) = ResponseStarted::channel();
        let line = build_line(summarizer.as_ref(), &request, now_millis(), started);
        tokio::pin!(line);
        tokio::select! {
            biased;
            result = &mut line => result,
            Ok(()) = response => {
                let _ = commands.send(Command::Started { part, build });
                line.await
            }
        }
      };
      let _ = commands.send(Command::Built {
        part,
        build,
        result,
        input: request.input,
      });
    });
    self.builds.insert(part, (build, task.abort_handle()));
  }

  fn current(&self, part: Part, build: u64) -> bool {
    self
      .builds
      .get(&part)
      .is_some_and(|(running, _)| *running == build)
  }

  fn wake_prefix_waiters(&mut self, part: Part, succeeded: bool) {
    for (waiter, request) in self.gate.finished(part, succeeded) {
      self.spawn_build(waiter, request);
    }
  }

  fn prepare(&mut self, part: Part) -> anyhow::Result<Prepared> {
    let Some(step) = self.chat.step(part) else {
      return Err(::core::convert::Into::into(anyhow::anyhow!(
        "node {}+{} has no sources",
        part.start(),
        part.count()
      )));
    };
    let input = step.input(|id| {
      self
        .store
        .read_indexed(&self.chat, id)
        .map(|(_, record)| (record.kind, record.text))
    })?;
    if input.len() <= NODE {
      self.save_node(part, input)?;
      return Ok(Prepared::Built);
    }
    let task = if let Step::Compress { message } = &step {
      compress_task(*message, &input)
    } else {
      let Step::Merge { left, right } = &step else {
        unreachable!("a step is a compression or a merge");
      };
      let half = part.count() / 2;
      let name = |start: u64| format!("{start}+{half}");
      merge_task(
        &name(part.start()),
        &name(part.start() + half),
        (part.start(), part.end() - 1),
        (left, right),
      )
    };
    Ok(Prepared::Model(NodeRequest {
      context: self.chat.context(part),
      task,
      input,
    }))
  }

  fn save_node(&mut self, part: Part, text: String) -> anyhow::Result<()> {
    let day = local_date()?;
    let record = NodeRecord {
      l: part.l,
      i: part.i,
      size: text.len(),
      text,
    };
    self.store.append_node(&record, &day)?;
    self.chat.insert_node(part, &record.text);
    self.failures.remove(&part);
    self.built_lines.push(MemoryLine {
      id: part.start(),
      count: part.count(),
      text: record.text,
    });
    Ok(())
  }

  fn built(&mut self, part: Part, result: anyhow::Result<String>, input: String) {
    self.builds.remove(&part);
    self.wake_prefix_waiters(part, result.is_ok());
    match result {
      Ok(text) => {
        if let Err(error) = self.save_node(part, text) {
          self.failed(part, &error, Lost::Disk);
        }
      }
      Err(error) => self.failed(part, &error, Lost::Call { input }),
    }
    self.pump();
  }

  fn failed(&mut self, part: Part, error: &anyhow::Error, lost: Lost) {
    let failure = self.failures.entry(part).or_insert(Failure {
      pend: Pend::Owed(FAILURES - 1),
      error: String::new(),
      generation: 0,
    });
    failure.generation += 1;
    let (pend, generation) = (failure.pend, failure.generation);
    let mut shown = format!("{error:#}");
    let pend = if let Lost::Call { mut input } = lost {
      let next = pend.after(compactor::Outcome::Failed);
      if let Pend::Made = next {
        input.truncate(cut(&input).len());
        let Err(cannot) = self.save_node(part, input) else {
          tracing::warn!(
              target: "chat_memory",
              "built {}+{} from its input after {FAILURES} failed summaries: {error:#}",
              part.start(),
              part.count()
          );
          return;
        };
        shown = format!("{cannot:#}");
        next.after(compactor::Outcome::Disk)
      } else {
        next
      }
    } else {
      pend.after(compactor::Outcome::Disk)
    };
    if let Some(failure) = self.failures.get_mut(&part) {
      failure.pend = pend;
      failure.error = shown;
    }
    if generation == 1 {
      tracing::warn!(
          target: "chat_memory",
          "cannot summarize {}+{}: {error:#}; retrying at the next message",
          part.start(),
          part.count()
      );
    }
    self.chat.mark_busy(part);
    let commands = self.commands.clone();
    let task = self.runtime.spawn(async move {
      tokio::time::sleep(RETRY).await;
      let _ = commands.send(Command::Retry { part, generation });
    });
    let retry = if self.view_waiters.is_empty() {
      Retry::Background(task.abort_handle())
    } else {
      Retry::Turn(task.abort_handle())
    };
    self.waiting.insert(part, retry);
  }

  fn add_view_waiter(&mut self, reply: oneshot::Sender<Outcome>, within: Duration, verbatim: u64) {
    let deadline = deadline(within);
    self.save_view();
    let end = self.chat.total().saturating_sub(verbatim);
    self.calls = Calls::Start;
    self.due = self.due.max(end);
    if self.chat.settled(end) {
      self.answer_waiters(std::iter::once(Waiter { end, reply }));
      return;
    }
    self
      .view_waiters
      .insert((deadline, self.next_waiter), Waiter { end, reply });
    self.next_waiter += 1;
    self.hold_for_turn();
    for (part, _) in self
      .waiting
      .extract_if(|_, retry| matches!(retry, Retry::Ready))
    {
      self.chat.release(part);
    }
    self.pump();
  }

  fn hold_for_turn(&mut self) {
    let held: HashSet<Part> = self.chat.hold_for_turn().into_iter().collect();
    if held.is_empty() {
      return;
    }
    held
      .iter()
      .filter_map(|part| self.builds.remove(part))
      .for_each(|(_, task)| task.abort());
    self.waiting.retain(|part, _| !held.contains(part));
    for (part, request) in self.gate.cancel(|part| held.contains(&part)) {
      self.spawn_build(part, request);
    }
  }

  fn turn_waits(&mut self) -> bool {
    self
      .view_waiters
      .retain(|_, waiter| !waiter.reply.is_closed());
    !self.view_waiters.is_empty()
  }

  fn close(&mut self, reply: oneshot::Sender<Outcome>, within: Duration) {
    self.calls = Calls::Closing;
    self.closers.push((deadline(within), reply));
    self.save_view();
    self.answer_closers();
  }

  fn answer_closers(&mut self) {
    let (idle, now) = (self.builds.is_empty(), Instant::now());
    for (deadline, reply) in std::mem::take(&mut self.closers) {
      if idle || deadline <= now {
        let _ = reply.send(Outcome::Ok(Reply::Closed));
      } else {
        self.closers.push((deadline, reply));
      }
    }
  }

  fn answer_waiters(&self, waiters: impl IntoIterator<Item = Waiter>) {
    for waiter in waiters {
      let _ = waiter.reply.send(self.history(waiter.end));
    }
  }

  fn wake_view_waiters(&mut self) -> bool {
    if !self.turn_waits() {
      return false;
    }
    let first_unbuilt = self.chat.first();
    let settled: Vec<Waiter> = self
      .view_waiters
      .extract_if(.., |_, waiter| waiter.end <= first_unbuilt)
      .map(|(_, waiter)| waiter)
      .collect();
    let answered = !settled.is_empty();
    self.answer_waiters(settled);
    answered
  }

  fn expire_waiters(&mut self) {
    let later = self.view_waiters.split_off(&(Instant::now(), u64::MAX));
    let expired = std::mem::replace(&mut self.view_waiters, later);
    if expired.is_empty() {
      return;
    }
    self.answer_waiters(expired.into_values());
    self.pump();
  }

  fn history(&self, end: u64) -> Outcome {
    let text = if end == 0 {
      Ok(String::new())
    } else {
      let parts = self.chat.view().kept(end);
      render_with(parts, self.chat.nodes(), VIEW_CEILING, |id| {
        self.excerpt(id)
      })
    };
    text
      .map(|text| Reply::Rendered {
        view: RenderedView {
          messages: end,
          text,
        },
      })
      .into()
  }

  fn persist(&mut self, next: Persistence) {
    self.persistence = next;
    if !matches!(self.persistence, Persistence::Running(_)) {
      return;
    }
    let dir = self.dir.clone();
    let commands = self.commands.clone();
    self.runtime.spawn_blocking(move || {
      let result = commit(&dir, &dir.join(".git"));
      let _ = commands.send(Command::Persisted(result));
    });
  }
}

impl Drop for Actor {
  fn drop(&mut self) {
    for (_, task) in self.builds.values() {
      task.abort();
    }
  }
}

fn deadline(within: Duration) -> Instant {
  let now = Instant::now();
  now
    .checked_add(within)
    .unwrap_or_else(|| now + Duration::from_secs(u64::from(u32::MAX)))
}

const IGNORED: [&str; 5] = [
  "lock",
  "lock.lock/",
  ".*.tmp",
  "prompt.json",
  saved::VIEW_FILE,
];

#[derive(Debug, thiserror::Error)]
pub(super) enum MemoryCommitError {
  #[error("cannot run git: {0}")]
  Spawn(#[source] std::io::Error),
  #[error("git {what} failed: {stderr}")]
  Git { what: &'static str, stderr: String },
  #[error("cannot read .gitignore: {0}")]
  ReadIgnore(#[source] std::io::Error),
  #[error("cannot write .gitignore: {0}")]
  WriteIgnore(#[source] std::io::Error),
}

pub(super) fn commit(dir: &Path, git_dir: &Path) -> Result<(), MemoryCommitError> {
  let git =
    |what: &'static str, args: &[&str]| -> Result<std::process::Output, MemoryCommitError> {
      let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
          "-c",
          "core.hooksPath=/dev/null",
          "-c",
          "commit.gpgsign=false",
        ])
        .arg(what)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(MemoryCommitError::Spawn)?;
      if output.status.success() {
        Ok(output)
      } else {
        Err(MemoryCommitError::Git {
          what,
          stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        })
      }
    };
  if !git_dir.exists() {
    git("init", &["-q"])?;
  }
  let ignore = dir.join(".gitignore");
  let mut ignored = optional(std::fs::read_to_string(&ignore))
    .map_err(MemoryCommitError::ReadIgnore)?
    .unwrap_or_default();
  let missing: Vec<&str> = IGNORED
    .into_iter()
    .filter(|entry| !ignored.lines().any(|line| line == *entry))
    .collect();
  if !missing.is_empty() {
    if !ignored.is_empty() && !ignored.ends_with('\n') {
      ignored.push('\n');
    }
    for entry in missing {
      ignored.push_str(entry);
      ignored.push('\n');
    }
    std::fs::write(&ignore, ignored).map_err(MemoryCommitError::WriteIgnore)?;
  }
  git(
    "rm",
    &["-q", "--cached", "--ignore-unmatch", "--", saved::VIEW_FILE],
  )?;
  git("add", &["-A"])?;
  let status = git("status", &["--porcelain"])?;
  if status.stdout.is_empty() {
    return Ok(());
  }
  git("commit", &["-q", "-m", "chat"]).map(|_| ())
}

pub(super) fn display_date(date: &str) -> String {
  let Some((day, time)) = date.split_once('T') else {
    return date.to_string();
  };
  let offset_at = time.find(['+', '-', 'Z']).unwrap_or(time.len());
  let (clock, offset) = time.split_at(offset_at);
  let clock = clock.split('.').next().unwrap_or(clock);
  let offset = if offset == "Z" { "+00:00" } else { offset };
  if offset.is_empty() {
    format!("{day} {clock}")
  } else {
    format!("{day} {clock} {offset}")
  }
}

fn local_date() -> anyhow::Result<String> {
  Ok(eukhe_platform::local_time(SystemTime::now())?.date())
}

fn now_millis() -> u64 {
  SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |duration| duration.as_millis() as u64)
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use crate::session::memory::compactor::tests::Scripted;
  use crate::session::memory::{Kind, Memory, NODE};

  use super::{MemoryCommitError, Persistence, Warning};

  #[test]
  fn coalesced_persists_run_only_after_success() {
    let queued = Persistence::Idle.requested().requested().requested();
    let failed = queued.finished(Err(MemoryCommitError::Spawn(std::io::Error::other("git"))));
    assert!(matches!(failed, Persistence::Failed));
    let retry = failed.requested();
    assert!(matches!(retry, Persistence::Running(Warning::Reported)));
    let again = retry.requested().requested().finished(Ok(()));
    assert!(matches!(again, Persistence::Running(Warning::New)));
    assert!(matches!(again.finished(Ok(())), Persistence::Idle));
  }

  #[tokio::test]
  async fn a_burst_checkpoints_the_view_on_close() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let memory = Memory::open(dir.path(), Scripted::with(Vec::new())).await?;
    let view = dir.path().join(super::saved::VIEW_FILE);
    let initial = std::fs::read(&view)?;
    memory.append(Kind::User, "one").await?;
    memory.append(Kind::User, "two").await?;
    assert_eq!(std::fs::read(&view)?, initial);
    memory.finish_calls(Duration::ZERO).await?;
    let parts: Vec<(u32, u64)> = serde_json::from_slice(&std::fs::read(view)?)?;
    assert_eq!(parts, [(0, 0), (0, 1)]);
    Ok(())
  }

  #[tokio::test]
  async fn more_turns_do_not_skip_the_retry_delay() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let script = Scripted::with(vec![Err(anyhow::anyhow!("overloaded"))]);
    let memory = Memory::open(dir.path(), script.clone()).await?;
    memory.append(Kind::User, &"x".repeat(NODE)).await?;
    memory.settled_history(Duration::ZERO, 0).await?;
    script.requested(1).await;
    assert_eq!(
      memory.status().await?.last_error.as_deref(),
      Some("overloaded")
    );
    for _ in 0..3 {
      memory.settled_history(Duration::ZERO, 0).await?;
    }
    assert_eq!(script.requests().len(), 1);
    Ok(())
  }
}
