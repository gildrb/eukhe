//! The owner's state, on its own thread: every read and write of the chat
//! files happens here, in order.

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
use crate::memory::chat::{Batch, Budgets, Chat, Nodes, Step, Zoom};
use crate::memory::compactor::{build_line, NodeRequest, ResponseStarted};
use crate::memory::prompts::{compress_task, merge_task};
use crate::memory::saved;
use crate::memory::store::{note_scope, LoadMode, MessageRecord, NodeRecord, ScopeMark, Store};
use crate::memory::view::{render_parts, NodeTexts, Part};
use crate::memory::{cut, labeled, AppendKey, Kind, FAILURES, NODE, RETRY};

/// How many recent messages a re-sent append checks for its own copy.
const DEDUPE_WINDOW: usize = 64;

/// Whether the compactor's quiet stretch is already announced to the
/// subscribers: a quiet stretch is announced once, and the next update
/// starts another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Quiescence {
    /// Work happened, or nothing has been announced yet.
    #[default]
    Working,
    /// The quiet stretch is announced.
    Announced,
}

pub(super) struct Actor {
    dir: PathBuf,
    chat: Chat,
    store: Store,
    summarizer: Arc<dyn Summarizer>,
    runtime: tokio::runtime::Handle,
    commands: mpsc::Sender<Command>,
    /// Turns waiting for the view to settle (§6), by deadline (H2.3), then
    /// arrival.
    view_waiters: BTreeMap<(Instant, u64), Waiter>,
    /// The due mark: the largest end a turn's wait asked for. The
    /// compactor starts only lines and merges that start before it
    /// (`laws/optchat.bend` H4): nothing is summarized before a request
    /// may show it.
    due: u64,
    /// The arrival number of the next waiter.
    next_waiter: u64,
    /// The newest keyed message of each append scope (keyed appends).
    scopes: HashMap<String, ScopeMark>,
    failures: HashMap<Part, Failure>,
    /// Nodes that failed and wait for their retry (a subset of the chat's
    /// busy set).
    waiting: HashSet<Part>,
    /// The running compactor calls, by node: the call's number (a result
    /// of a call cancelled since is ignored) and its task, which the owner
    /// aborts when it stops or a waiting turn holds the node back.
    builds: HashMap<Part, (u64, tokio::task::AbortHandle)>,
    /// The number of the next compactor call.
    next_build: u64,
    /// Where updates go (display only: never logged, never sent to a
    /// model).
    subscribers: Vec<tokio::sync::mpsc::UnboundedSender<MemoryUpdate>>,
    /// Nodes built in the current step, published when it ends.
    built_lines: Vec<MemoryLine>,
    /// Whether the quiet stretch is already announced.
    quiescence: Quiescence,
    /// Why the last save of `view.json` failed; cleared by the next
    /// successful one (every change saves the whole view again).
    save_error: Option<String>,
    /// One writer per new cache prefix (§3.3).
    gate: PrefixGate,
    persisting: bool,
    persist_again: bool,
    persist_reported: bool,
    /// Whether compactor calls may start.
    calls: Calls,
    /// The closes waiting for the running calls to end, with their
    /// deadline.
    closers: Vec<(Instant, oneshot::Sender<Outcome>)>,
}

/// Whether compactor calls may start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Calls {
    Start,
    /// The session closes: no call starts until a turn waits for the view
    /// again; the running ones finish.
    Closing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Failure {
    /// The failed calls the node has left before the cap
    /// (laws/compactor.bend R10).
    pend: Pend,
    error: String,
    generation: u64,
}

/// A turn waiting for the lines that start before message `end`.
struct Waiter {
    end: u64,
    reply: oneshot::Sender<Outcome>,
}

/// Why a call of a node ended without its line.
enum Lost {
    /// The model call failed: the node's input, kept from the call, for
    /// the cap.
    Call { input: String },
    /// The disk failed: the node's input could not be read, or its line
    /// not saved.
    Disk,
}

/// The built nodes, with the input cut to [`NODE`] bytes standing in for
/// each view line not built yet: the view a turn takes at its deadline.
struct WithInputs<'a> {
    nodes: &'a Nodes,
    inputs: HashMap<Part, String>,
}

impl NodeTexts for WithInputs<'_> {
    fn node_text(&self, part: Part) -> Option<&str> {
        self.nodes
            .node_text(part)
            .or_else(|| self.inputs.get(&part).map(String::as_str))
    }
}

enum Prepared {
    Free(String),
    Model(NodeRequest),
}

impl Actor {
    pub(super) fn load(
        dir: &Path,
        summarizer: Arc<dyn Summarizer>,
        runtime: tokio::runtime::Handle,
        commands: mpsc::Sender<Command>,
    ) -> anyhow::Result<Actor> {
        let (mut store, mut loaded) = Store::open(dir, LoadMode::Repair)?;
        let mut problems = loaded.problems.clone();
        let scopes = std::mem::take(&mut loaded.scopes);
        let saved_view = readable(saved::load_view(dir), saved::VIEW_FILE, &mut problems)?;
        let (chat, unlogged) = Chat::from_loaded(
            Budgets::default(),
            loaded,
            saved_view.clone(),
            &mut problems,
        );
        if !unlogged.is_empty() {
            let day = crate::platform::local_time(SystemTime::now())?.date();
            for record in &unlogged {
                store.append_merge(record, &day)?;
            }
        }
        // `view.json` is a cache of the fold.
        if saved_view.as_deref() != Some(chat.view().parts()) {
            saved::save_view(dir, chat.view().parts())?;
        }
        for problem in problems {
            tracing::warn!(target: "chat_memory", "{problem}");
        }
        let mut actor = Actor {
            dir: dir.to_path_buf(),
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
            waiting: HashSet::new(),
            builds: HashMap::new(),
            next_build: 0,
            subscribers: Vec::new(),
            built_lines: Vec::new(),
            quiescence: Quiescence::Working,
            save_error: None,
            gate: PrefixGate::default(),
            persisting: false,
            persist_again: false,
            persist_reported: false,
            calls: Calls::Start,
            closers: Vec::new(),
        };
        actor.pump();
        actor.built_lines.clear();
        Ok(actor)
    }

    /// Handle commands in order; between them, answer the turns and the
    /// closes whose deadline passed. The deadlines run on this thread's
    /// clock.
    pub(super) fn run(mut self, receiver: &mpsc::Receiver<Command>) {
        loop {
            let turn = self
                .view_waiters
                .keys()
                .next()
                .map(|(deadline, _)| *deadline);
            let close = self.closers.iter().map(|(deadline, _)| *deadline).min();
            let next = match turn.into_iter().chain(close).min() {
                None => receiver
                    .recv()
                    .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
                Some(deadline) => {
                    receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                }
            };
            let command = match next {
                Ok(command) => command,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    self.expire_waiters();
                    self.answer_closers();
                    self.publish_built();
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            };
            match command {
                Command::Request { request, reply } => self.handle(request, reply),
                Command::Subscribe { sender } => self.subscribers.push(sender),
                Command::Started { part, build } => {
                    if self.current(part, build) {
                        // The prefix is written: its waiters read it now.
                        for (waiter, request) in self.gate.finished(part, true) {
                            self.spawn_build(waiter, request);
                        }
                    }
                }
                Command::Built {
                    part,
                    build,
                    result,
                    input,
                } => {
                    if self.current(part, build) {
                        self.built(part, result, input);
                    }
                }
                Command::Retry { part, generation } => {
                    let current = self
                        .failures
                        .get(&part)
                        .is_some_and(|failure| failure.generation == generation);
                    // The delayed retry serves a waiting turn: with none
                    // waiting, the node waits for the next message.
                    if current && self.turn_waits() && self.waiting.remove(&part) {
                        self.chat.release(part);
                        self.pump();
                    }
                }
                Command::Persisted(result) => self.persisted(result),
                Command::Shutdown => return,
            }
            self.answer_closers();
            self.publish_built();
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
                key: Some(key),
                images,
            } => match self.scopes.get(&key.scope) {
                Some(mark) if key.seq <= mark.seq => Ok(Reply::AlreadyAppended { id: mark.id }),
                Some(_) | None => self
                    .append(kind, text, &images, date, dedupe, Some(key))
                    .map(|id| Reply::Appended { id }),
            },
            Request::Append {
                kind,
                text,
                date,
                dedupe,
                key: None,
                images,
            } => self
                .append(kind, text, &images, date, dedupe, None)
                .map(|id| Reply::Appended { id }),
            Request::Import { items } => self.import(items),
            Request::Render => {
                let view = self.rendered();
                self.publish(&MemoryUpdate::Retrieved {
                    messages: view.messages,
                    view_bytes: self.chat.view().size() as u64,
                });
                Ok(Reply::Rendered { view })
            }
            Request::Zoom { id, count } => {
                self.zoom(id, count).map(|zoomed| Reply::Zoomed { zoomed })
            }
            Request::Date { id } => Ok(Reply::Text {
                text: match self.chat.message(id) {
                    Some(meta) => display_date(&meta.date),
                    None => format!("No message {id}."),
                },
            }),
            Request::Tree { node } => crate::memory::tree::level(&self.chat, &self.store, node)
                .map(|level| Reply::Tree { level }),
            Request::Status => Ok(Reply::Status {
                status: self.status(),
            }),
            Request::Persist => {
                self.persist();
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
            // A connection streams its subscription itself; a request
            // channel has nowhere to stream it to.
            Request::Subscribe => Err(anyhow::anyhow!(
                "a subscription needs a connection of its own"
            )),
        };
        // The requester may have stopped waiting; the work is done either way.
        let _ = reply.send(match outcome {
            Ok(reply) => Outcome::Ok(reply),
            Err(error) => Outcome::Error(format!("{error:#}")),
        });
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
            let total = self.chat.total();
            for id in (total.saturating_sub(DEDUPE_WINDOW as u64)..total).rev() {
                let Some(meta) = self.chat.message(id) else {
                    continue;
                };
                if meta.kind == kind && meta.date == date {
                    let record = self.store.read_message(meta)?;
                    if record.text == text {
                        return Ok(id);
                    }
                }
            }
        }
        let id = self.write_message(kind, text, images, date, key)?;
        self.save_view();
        self.retry_failed();
        self.pump();
        Ok(id)
    }

    /// Log one message: its images first (§5: `zoom(id, 1)` gives them
    /// back), then its line.
    fn write_message(
        &mut self,
        kind: Kind,
        text: String,
        images: &[ImageContent],
        date: String,
        key: Option<AppendKey>,
    ) -> anyhow::Result<u64> {
        let day = crate::platform::local_time(SystemTime::now())?.date();
        let i = self.chat.total();
        saved::save_images(&self.dir, i, images)?;
        let record = MessageRecord {
            i,
            kind,
            size: labeled(kind, &text).len(),
            text,
            date,
            key,
        };
        let meta = self.store.append_message(&record, &day)?;
        if let Some(key) = &record.key {
            note_scope(&mut self.scopes, key, i);
        }
        let (id, batch) = self.chat.push_message(meta);
        if let Some(batch) = batch {
            // Logged even when it merged nothing: a restart reads whether
            // the view is still shrinking from it.
            self.store.append_merge(&batch.record(), &day)?;
            if !batch.merged.is_empty() {
                self.publish_batch(&batch);
            }
        }
        Ok(id)
    }

    fn import(&mut self, items: Vec<ImportItem>) -> anyhow::Result<Reply> {
        let first = self.chat.total();
        let count = items.len() as u64;
        for item in items {
            self.write_message(item.kind, item.text, &[], item.date, None)?;
        }
        self.save_view();
        self.retry_failed();
        self.pump();
        Ok(Reply::Imported { first, count })
    }

    /// Save the view after a change (§3.2). A failure is reported in the
    /// status and the log, and the next change saves the whole view again.
    fn save_view(&mut self) {
        match saved::save_view(&self.dir, self.chat.view().parts()) {
            Ok(()) => self.save_error = None,
            Err(error) => {
                let error = format!("cannot save {}: {error}", saved::VIEW_FILE);
                if self.save_error.as_deref() != Some(error.as_str()) {
                    tracing::warn!(target: "chat_memory", "{error}");
                }
                self.save_error = Some(error);
            }
        }
    }

    /// A new message tries every failed node again at once (§4: "A failed
    /// call is tried again at the next message").
    fn retry_failed(&mut self) {
        for part in self.waiting.drain() {
            if let Some(failure) = self.failures.get_mut(&part) {
                // Invalidate the pending delayed retry.
                failure.generation += 1;
            }
            self.chat.release(part);
        }
    }

    /// `zoom(id, n)`; a message zoomed whole comes with its images (§5).
    fn zoom(&self, id: u64, count: u64) -> anyhow::Result<Zoomed> {
        Ok(match self.chat.zoom(id, count) {
            Zoom::Message(id) => {
                let meta = self
                    .chat
                    .message(id)
                    .ok_or_else(|| anyhow::anyhow!("message {id} is not indexed"))?;
                let record = self.store.read_message(meta)?;
                Zoomed {
                    text: format!("{id}+0|{}", labeled(record.kind, &record.text)),
                    images: saved::load_images(&self.dir, id)?,
                }
            }
            Zoom::Lines(text) => Zoomed {
                text,
                images: Vec::new(),
            },
            Zoom::NoLine => Zoomed {
                text: format!("No line {id}+{count}."),
                images: Vec::new(),
            },
        })
    }

    fn status(&mut self) -> MemoryStatus {
        let first = self.chat.first();
        MemoryStatus {
            messages: self.chat.total(),
            nodes: self.chat.nodes().len() as u64,
            view_lines: self.chat.view().parts().len() as u64,
            view_bytes: self.chat.view().size() as u64,
            unsummarized: self.chat.total() - first,
            running: self.chat.busy_count() as u64,
            last_error: self.save_error.clone().or_else(|| {
                self.failures
                    .values()
                    .max_by_key(|failure| failure.generation)
                    .map(|failure| failure.error.clone())
            }),
        }
    }

    /// Send `update` to every subscriber still listening.
    fn publish(&mut self, update: &MemoryUpdate) {
        // Any update but the quiet one starts a new stretch to announce.
        self.quiescence = match update {
            MemoryUpdate::Summarized { .. }
            | MemoryUpdate::Merged { .. }
            | MemoryUpdate::Retrieved { .. } => Quiescence::Working,
            MemoryUpdate::Quiesced => Quiescence::Announced,
        };
        self.subscribers
            .retain(|subscriber| subscriber.send(update.clone()).is_ok());
    }

    /// The nodes built in this step, as one update.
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
        // Lines built before the batch come first.
        self.publish_built();
        self.publish(&MemoryUpdate::Merged {
            pairs: batch.merged.len() as u64,
            before_bytes: batch.before as u64,
            after_bytes: batch.after as u64,
        });
    }

    /// Start every node the pump allows: while a turn waits, only the
    /// view's unbuilt lines (H2.1). Free nodes (a short message, two short
    /// children) are built at once; the others go to the model. Waking the
    /// waiting turns ends their demand: the merges they held back start.
    fn pump(&mut self) {
        loop {
            let demand = if self.turn_waits() {
                Demand::Turn
            } else {
                Demand::Background
            };
            let mut built = false;
            // A closing session starts nothing: its process is about to go.
            let parts = match self.calls {
                Calls::Closing => Vec::new(),
                Calls::Start => self.chat.candidates(demand, self.due),
            };
            for part in parts {
                match self.prepare(part) {
                    Ok(Prepared::Free(text)) => match self.save_node(part, &text) {
                        Ok(()) => built = true,
                        Err(error) => self.failed(part, &error, Lost::Disk),
                    },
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
        // Nothing in flight and nothing left to do: announce the quiet
        // stretch once, so a client can clear its working marker.
        if self.quiescence == Quiescence::Working && self.chat.busy_count() == 0 {
            self.publish(&MemoryUpdate::Quiesced);
        }
    }

    /// Ask the model for node `part`'s line off the actor thread. Its
    /// response's start frees the calls waiting for its prefix (§3.3),
    /// before the line is done.
    fn spawn_build(&mut self, part: Part, request: NodeRequest) {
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
                        // Sent before `Built`: the actor sees them in order.
                        let _ = commands.send(Command::Started { part, build });
                        line.await
                    }
                }
            };
            // A stopped owner no longer needs the line.
            let _ = commands.send(Command::Built {
                part,
                build,
                result,
                input: request.input,
            });
        });
        self.builds.insert(part, (build, task.abort_handle()));
    }

    /// Whether `build` is node `part`'s running call (not one cancelled
    /// since).
    fn current(&self, part: Part, build: u64) -> bool {
        self.builds
            .get(&part)
            .is_some_and(|(running, _)| *running == build)
    }

    fn prepare(&mut self, part: Part) -> anyhow::Result<Prepared> {
        let (step, input) = self.source(part)?;
        if input.len() <= NODE {
            return Ok(Prepared::Free(input));
        }
        let task = match &step {
            Step::Compress { message } => compress_task(*message, &input),
            Step::Merge { left, right } => {
                let half = part.count() / 2;
                let name = |start: u64| format!("{start}+{half}");
                merge_task(
                    &name(part.start()),
                    &name(part.start() + half),
                    (part.start(), part.end() - 1),
                    (left, right),
                )
            }
        };
        Ok(Prepared::Model(NodeRequest {
            context: self.chat.context(part),
            task,
            input,
        }))
    }

    /// How node `part` is built, and its input (§2): a message is read
    /// from the log.
    fn source(&self, part: Part) -> anyhow::Result<(Step, String)> {
        let step = self.chat.step(part).ok_or_else(|| {
            anyhow::anyhow!("node {}+{} has no sources", part.start(), part.count())
        })?;
        let input = step.input(|id| {
            let meta = self
                .chat
                .message(id)
                .ok_or_else(|| anyhow::anyhow!("message {id} is not indexed"))?;
            let record = self.store.read_message(meta)?;
            Ok((record.kind, record.text))
        })?;
        Ok((step, input))
    }

    fn save_node(&mut self, part: Part, text: &str) -> anyhow::Result<()> {
        let day = crate::platform::local_time(SystemTime::now())?.date();
        self.store.append_node(
            &NodeRecord {
                l: part.l,
                i: part.i,
                text: text.to_string(),
                size: text.len(),
            },
            &day,
        )?;
        self.chat.insert_node(part, text);
        self.failures.remove(&part);
        self.built_lines.push(MemoryLine {
            id: part.start(),
            count: part.count(),
            text: text.to_string(),
        });
        Ok(())
    }

    fn built(&mut self, part: Part, result: anyhow::Result<String>, input: String) {
        self.builds.remove(&part);
        for (waiter, request) in self.gate.finished(part, result.is_ok()) {
            self.spawn_build(waiter, request);
        }
        match result {
            Ok(text) => {
                if let Err(error) = self.save_node(part, &text) {
                    self.failed(part, &error, Lost::Disk);
                }
            }
            Err(error) => self.failed(part, &error, Lost::Call { input }),
        }
        self.pump();
    }

    /// A call of node `part` ended without its line; [`Pend::after`] counts
    /// it (laws/compactor.bend R10). A failed model call counts down, and
    /// the one with no failures left saves the node's input, kept from the
    /// call, cut to [`NODE`] bytes: only that save can fail, and then the
    /// disk did. A failed read of the input or save of a line is the
    /// disk's and counts nothing. Unbuilt, the node stays busy: tried
    /// again at the next
    /// message or turn, and after [`RETRY`] while a turn waits; an idle
    /// chat makes no call for it.
    fn failed(&mut self, part: Part, error: &anyhow::Error, lost: Lost) {
        let failure = self.failures.entry(part).or_insert(Failure {
            pend: Pend::Owed(FAILURES - 1),
            error: String::new(),
            generation: 0,
        });
        failure.generation += 1;
        let (pend, generation) = (failure.pend, failure.generation);
        let mut shown = format!("{error:#}");
        let pend = match lost {
            Lost::Disk => pend.after(compactor::Outcome::Disk),
            Lost::Call { mut input } => match pend.after(compactor::Outcome::Failed) {
                Pend::Made => {
                    input.truncate(cut(&input).len());
                    match self.save_node(part, &input) {
                        Ok(()) => {
                            tracing::warn!(
                                target: "chat_memory",
                                "built {}+{} from its input after {FAILURES} failed summaries: {error:#}",
                                part.start(),
                                part.count()
                            );
                            return;
                        }
                        Err(cannot) => {
                            shown = format!("{cannot:#}");
                            pend.after(compactor::Outcome::Disk)
                        }
                    }
                }
                owed @ Pend::Owed(_) => owed,
            },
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
        self.waiting.insert(part);
        if self.turn_waits() {
            let commands = self.commands.clone();
            self.runtime.spawn(async move {
                tokio::time::sleep(RETRY).await;
                let _ = commands.send(Command::Retry { part, generation });
            });
        }
    }

    /// A turn waits for the lines that start before `end = T - verbatim`:
    /// they become due (the compactor may build them now), and they are
    /// rendered at once when each is a summary, else by
    /// [`Actor::wake_view_waiters`] in the step that builds the last one
    /// (§6), or as they are once `within` passes (H2.3). Like a new
    /// message, the wait tries every failed node again now.
    fn add_view_waiter(
        &mut self,
        reply: oneshot::Sender<Outcome>,
        within: Duration,
        verbatim: u64,
    ) {
        let end = self.chat.total().saturating_sub(verbatim);
        // A turn waits: the chat is in use again.
        self.calls = Calls::Start;
        self.due = self.due.max(end);
        if self.chat.settled(end) {
            // The requester may have stopped waiting.
            let _ = reply.send(Outcome::Ok(Reply::Rendered {
                view: self.history(end),
            }));
            return;
        }
        // A deadline past any clock waits as long as the clock can count.
        let now = Instant::now();
        let deadline = now
            .checked_add(within)
            .unwrap_or_else(|| now + Duration::from_secs(u64::from(u32::MAX)));
        self.view_waiters
            .insert((deadline, self.next_waiter), Waiter { end, reply });
        self.next_waiter += 1;
        self.hold_for_turn();
        self.retry_failed();
        self.pump();
    }

    /// A turn starts to wait (H2.1): every call of a node that is not a
    /// view line still unbuilt stops now, so the lines the turn needs take
    /// its slot (on a provider that serves one request at a time, a merge
    /// would hold it for a whole call). A stopped call is no failure: its
    /// node goes back to the queue and starts once no turn waits.
    fn hold_for_turn(&mut self) {
        let held: HashSet<Part> = self.chat.hold_for_turn().into_iter().collect();
        if held.is_empty() {
            return;
        }
        for part in &held {
            if let Some((_, task)) = self.builds.remove(part) {
                task.abort();
            }
        }
        self.waiting.retain(|part| !held.contains(part));
        for (part, request) in self.gate.cancel(|part| held.contains(&part)) {
            self.spawn_build(part, request);
        }
    }

    /// Whether a turn waits for the view; a turn that stopped waiting is
    /// dropped.
    fn turn_waits(&mut self) -> bool {
        self.view_waiters
            .retain(|_, waiter| !waiter.reply.is_closed());
        !self.view_waiters.is_empty()
    }

    /// The session closes (`within` from now at most): no call starts from
    /// now on, and the close is answered once the running calls end.
    fn close(&mut self, reply: oneshot::Sender<Outcome>, within: Duration) {
        self.calls = Calls::Closing;
        let now = Instant::now();
        let deadline = now
            .checked_add(within)
            .unwrap_or_else(|| now + Duration::from_secs(u64::from(u32::MAX)));
        self.closers.push((deadline, reply));
        self.answer_closers();
    }

    /// Answer every close once no call runs, and each one whose deadline
    /// passed.
    fn answer_closers(&mut self) {
        if self.closers.is_empty() {
            return;
        }
        let (idle, now) = (self.builds.is_empty(), Instant::now());
        for (deadline, reply) in std::mem::take(&mut self.closers) {
            if idle || deadline <= now {
                // The closing session may have stopped waiting.
                let _ = reply.send(Outcome::Ok(Reply::Closed));
            } else {
                self.closers.push((deadline, reply));
            }
        }
    }

    /// Answer the waiting turns whose lines are all summaries: the check
    /// and the render are one step, so the view they get is the one that
    /// was checked (an append can only come after). Returns whether it
    /// answered any.
    fn wake_view_waiters(&mut self) -> bool {
        if !self.turn_waits() {
            return false;
        }
        let settled: Vec<(Instant, u64)> = self
            .view_waiters
            .iter()
            .filter(|(_, waiter)| self.chat.settled(waiter.end))
            .map(|(key, _)| *key)
            .collect();
        for key in &settled {
            if let Some(waiter) = self.view_waiters.remove(key) {
                // A waiter that went away just now loses only its own view.
                let _ = waiter.reply.send(Outcome::Ok(Reply::Rendered {
                    view: self.history(waiter.end),
                }));
            }
        }
        !settled.is_empty()
    }

    /// Answer the turns whose deadline passed with their lines as they are
    /// (H2.3); the merges they held back may start then.
    fn expire_waiters(&mut self) {
        let later = self.view_waiters.split_off(&(Instant::now(), u64::MAX));
        let expired = std::mem::replace(&mut self.view_waiters, later);
        if expired.is_empty() {
            return;
        }
        for waiter in expired.into_values() {
            let _ = waiter.reply.send(self.deadline_view(waiter.end));
        }
        self.pump();
    }

    fn rendered(&self) -> RenderedView {
        RenderedView {
            messages: self.chat.total(),
            text: self.chat.render(),
        }
    }

    /// The lines a request showing the history before message `end` keeps
    /// (`laws/thread.bend`), framed as the view is, over `end` messages; no
    /// lines, no frame.
    fn history(&self, end: u64) -> RenderedView {
        kept_view(self.chat.view().kept(end), end, self.chat.nodes())
    }

    /// The lines before `end` as they are, each line not built yet shown
    /// as its input cut to [`NODE`] bytes: what a turn takes when its
    /// deadline passes (H2.3). Only a failed read of the log is an error.
    fn deadline_view(&self, end: u64) -> Outcome {
        let nodes = self.chat.nodes();
        let kept = self.chat.view().kept(end);
        let mut inputs = HashMap::new();
        for &part in kept {
            if nodes.node_text(part).is_some() {
                continue;
            }
            match self.source(part) {
                Ok((_, mut input)) => {
                    input.truncate(cut(&input).len());
                    inputs.insert(part, input);
                }
                Err(error) => return Outcome::Error(format!("{error:#}")),
            }
        }
        Outcome::Ok(Reply::Rendered {
            view: kept_view(kept, end, &WithInputs { nodes, inputs }),
        })
    }

    /// Commit the chat with git off the actor thread; a request that comes
    /// while a commit runs commits again after it.
    fn persist(&mut self) {
        if self.persisting {
            self.persist_again = true;
            return;
        }
        self.persisting = true;
        let dir = self.dir.clone();
        let commands = self.commands.clone();
        self.runtime.spawn_blocking(move || {
            let result = commit(&dir, &dir.join(".git"));
            let _ = commands.send(Command::Persisted(result));
        });
    }

    fn persisted(&mut self, result: Result<(), MemoryCommitError>) {
        self.persisting = false;
        match result {
            Ok(()) => self.persist_reported = false,
            Err(error) => {
                if !self.persist_reported {
                    self.persist_reported = true;
                    tracing::warn!(target: "chat_memory", "cannot commit the chat: {error}");
                }
            }
        }
        if self.persist_again {
            self.persist_again = false;
            self.persist();
        }
    }
}

impl Drop for Actor {
    fn drop(&mut self) {
        // A stopped owner's compactor calls stop with it: their lines would
        // have nowhere to go, and dropping a call cancels its request.
        for (_, task) in self.builds.values() {
            task.abort();
        }
    }
}

/// `kept` lines over `end` messages, rendered: empty (no lines, no frame,
/// no messages) when there are none.
fn kept_view(kept: &[Part], end: u64, tree: &impl NodeTexts) -> RenderedView {
    if kept.is_empty() {
        return RenderedView {
            messages: 0,
            text: String::new(),
        };
    }
    RenderedView {
        messages: end,
        text: render_parts(kept, tree),
    }
}

/// A saved file's content; a damaged one is a load problem (the chat
/// works without it), any other read error fails the load.
fn readable<T>(
    loaded: std::io::Result<Option<T>>,
    file: &str,
    problems: &mut Vec<String>,
) -> anyhow::Result<Option<T>> {
    match loaded {
        Ok(value) => Ok(value),
        Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
            problems.push(format!("ignored a damaged {file}: {error}"));
            Ok(None)
        }
        Err(error) => Err(anyhow::Error::new(error).context(format!("cannot read {file}"))),
    }
}

/// The chat directory's runtime files, never committed: the lock socket,
/// the takeover lock, the turn file, the temporary files of atomic saves,
/// the compaction prompt older versions saved, and the view cache (a fold
/// of the logs).
const IGNORED: [&str; 5] = [
    "lock",
    "lock.lock/",
    ".*.tmp",
    "prompt.json",
    saved::VIEW_FILE,
];

/// Why the chat directory was not committed.
#[derive(Debug, thiserror::Error)]
pub(super) enum MemoryCommitError {
    #[error("cannot run git: {0}")]
    Spawn(#[source] std::io::Error),
    /// A git step exited unsuccessfully: its trimmed stderr.
    #[error("git {what} failed: {stderr}")]
    Git { what: &'static str, stderr: String },
    #[error("cannot read .gitignore: {0}")]
    ReadIgnore(#[source] std::io::Error),
    #[error("cannot write .gitignore: {0}")]
    WriteIgnore(#[source] std::io::Error),
}

/// `git add` + `git commit` of the chat directory, initializing the repo on
/// first use. The runtime files are ignored (an ignore file from before a
/// runtime file existed gets its line); hooks and signing are off so a
/// global configuration cannot block or prompt in the background.
pub(super) fn commit(dir: &Path, git_dir: &Path) -> Result<(), MemoryCommitError> {
    let git = |args: &[&str]| -> Result<std::process::Output, MemoryCommitError> {
        std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(MemoryCommitError::Spawn)
    };
    let check = |output: std::process::Output,
                 what: &'static str|
     -> Result<std::process::Output, MemoryCommitError> {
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
        check(git(&["init", "-q"])?, "init")?;
    }
    let ignore = dir.join(".gitignore");
    let mut ignored = match std::fs::read_to_string(&ignore) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(MemoryCommitError::ReadIgnore(error)),
    };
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
    // A chat committed before the view was a cache tracks it: untrack it.
    check(
        git(&[
            "rm",
            "-q",
            "--cached",
            "--ignore-unmatch",
            "--",
            saved::VIEW_FILE,
        ])?,
        "rm",
    )?;
    check(git(&["add", "-A"])?, "add")?;
    let status = check(git(&["status", "--porcelain"])?, "status")?;
    if status.stdout.is_empty() {
        return Ok(());
    }
    check(git(&["commit", "-q", "-m", "chat"])?, "commit").map(|_| ())
}

/// A stored ISO date as the local date and time `date(id)` answers:
/// `2026-10-05T09:32:11.123+02:00` reads `2026-10-05 09:32:11 +02:00`; a
/// bare date passes through.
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

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis() as u64)
}
