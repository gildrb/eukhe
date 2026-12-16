//! The event bridge of the shown conversation: `watch_events` batches are
//! translated to wire events under the session-core lock (so the event
//! sequence and the attach snapshot's mirror advance together), coalesced
//! `message_update`s flush every 50 ms, inbox changes become
//! `session_action_update` (with the queued inputs' previews read from the
//! `pi.inbox` document), loop document changes become `loop_update`,
//! changes of the `eukhe.effects` ledger become `unknown_effects_update`
//! and `ran_effects_update`, and main's
//! workers and the session's run pause land on the view (summary
//! `workers`, `isPaused`).

use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use eukhe_chord::context::{with_cancel, CancelContext, Context, BACKGROUND_CONTEXT};
use eukhe_chord::json::{from_json, JsonValue};
use eukhe_chord::AttachedReplicatedState;
use eukhe_core::durable::children::{watch_workers, RunPause};
use eukhe_core::durable::{ProviderWireEvent, SessionShape};
use eukhe_durable::harness::effects::{watch_ran_effects, watch_unknown_effects};
use eukhe_durable::harness::types::{
    ConversationAbortOptions, InputEntry, InputSubmissionDraft, WhenBusy,
};
use eukhe_durable::harness::{
    watch_events, AgentEvent, AgentEventBatch, AgentEventStream, Conversation, Harness, InboxItem,
    InboxState, INBOX_DOC, LIVE_DOC,
};
use eukhe_durable::session::{SessionError, SessionResult, WatchListenerError};
use eukhe_durable::types::{ConversationId, DocumentReaderExt, SubmissionId};
use eukhe_types::daemon::{SessionActionActive, SessionEvent, SessionWorker};
use eukhe_types::effects::{RanEffect, UnknownEffect};
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::loop_mode::LoopStatus;
use eukhe_types::pi_ai::{UserContent, UserContentBlock};
use eukhe_types::session::AgentMessage;
use futures::FutureExt as _;
use serde_json::{json, Value};
use tokio::task::JoinHandle;

use super::lock;
use super::suspended::resubmit_request;
use super::translator::{CoalesceMode, EventTranslator, RetryPolicySource};
use crate::worker::{EventPump, SessionCore};

/// How often a parked `message_update` flushes.
pub(crate) const UPDATE_FLUSH_INTERVAL: Duration = Duration::from_millis(50);

/// Bridges are numbered so a stopped bridge's late callbacks never touch
/// its successor's view.
static NEXT_EPOCH: AtomicU64 = AtomicU64::new(1);

/// How a queued input waits in the inbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum QueuedMode {
    Steer,
    FollowUp,
}

impl QueuedMode {
    /// Both lanes retain inbox, suspended, then held order.
    pub(crate) fn split<T>(inputs: impl Iterator<Item = (Self, T)>) -> (Vec<T>, Vec<T>) {
        let mut steering = Vec::new();
        let mut follow_ups = Vec::new();
        for (mode, item) in inputs {
            match mode {
                Self::Steer => steering.push(item),
                Self::FollowUp => follow_ups.push(item),
            }
        }
        (steering, follow_ups)
    }
}

impl From<WhenBusy> for QueuedMode {
    fn from(mode: WhenBusy) -> Self {
        match mode {
            WhenBusy::Steer => Self::Steer,
            WhenBusy::FollowUp | WhenBusy::Reject => Self::FollowUp,
        }
    }
}

impl From<QueuedMode> for WhenBusy {
    fn from(mode: QueuedMode) -> Self {
        match mode {
            QueuedMode::Steer => Self::Steer,
            QueuedMode::FollowUp => Self::FollowUp,
        }
    }
}

/// One queued input with its preview text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct QueuedInput {
    pub(crate) id: SubmissionId,
    pub(crate) mode: QueuedMode,
    /// The queue-strip preview.
    pub(crate) text: String,
    pub(crate) content: UserContent,
    /// The entry the input is placed as when not `pi.user` (an injected
    /// custom turn's `eukhe.custom` row).
    pub(crate) entry: Option<InputEntry>,
    pub(crate) origin: InputOrigin,
    /// The request id a resubmission of the input carries
    /// (`suspended::WithdrawnInput::request`): a queued submission's is
    /// `resubmit:<id>`; none for a withdrawn input stored without one.
    pub(crate) request: Option<String>,
}

/// The shown conversation's state on the session core.
pub(crate) struct ShownView {
    pub(crate) epoch: u64,
    pub(crate) translator: EventTranslator,
    /// Queued inputs (steer/follow-up) in inbox order; writes are not shown.
    pub(crate) inbox: Vec<QueuedInput>,
    /// The queue projection's active action (TS `getSessionActionSnapshot`
    /// reads the store's first active action): the labeled row of a
    /// queue-visible delivery the run is working through, at its phase
    /// (`preparing` at pickup, `committing` once the turn's first row
    /// landed, `running` at its first assistant frame), cleared when the
    /// run ends.
    pub(crate) active: Option<SessionActionActive>,
    /// The ledger of effects whose outcome a restart could not tell
    /// (`unknown_effects_update` payload), oldest first.
    pub(crate) unknown_effects: Vec<UnknownEffect>,
    /// The ledger of irreversible effects that ran (`ran_effects_update`
    /// payload), by id.
    pub(crate) ran_effects: Vec<RanEffect>,
    /// The served loop (`loop_update` payload); `None` until the loop
    /// watch read it.
    pub(crate) loop_status: Option<LoopStatus>,
    /// The served acceptance (`acceptance_update` payload); `Null` while
    /// the conversation has no checks and no claim.
    pub(crate) acceptance: Value,
    /// Main's workers (summary `workers`), in creation order.
    pub(crate) workers: Vec<SessionWorker>,
    /// This session's run is paused (summary `isPaused`).
    pub(crate) paused: bool,
}

/// The shown conversation's committed state as the Harness holds it: the
/// lifecycle truth busy derives from (ADR 0004), never the wire mirror. A
/// mirror only hears a run end that reaches its event stream, so a
/// Harness that fails mid-run would leave it busy forever.
pub(crate) struct DurableView {
    harness: Harness,
    state: AttachedReplicatedState,
}

impl DurableView {
    /// A run is live: the committed `pi.live.run`, on a Harness that is
    /// still usable (a closed or failed Harness runs nothing; a failed one
    /// resumes its run only when reopened from Storage).
    pub(crate) fn run_live(&self) -> bool {
        self.harness.assert_usable().is_ok()
            && self.state.value()["docs"][LIVE_DOC.definition().kind]["run"].is_object()
    }
}

/// Run activity flips the bridge reports to the worker (journal busy
/// verdict, roster push, idle waiters).
pub(crate) type RunHook = Arc<dyn Fn(RunChange) + Send + Sync>;

/// A run started, retried, or ended on the shown conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RunChange {
    Started,
    /// An automatic provider retry began (the run stays busy).
    RetryStarted,
    /// The run ended; `error_hold` is the provider error of a run whose
    /// last assistant message failed (the pane's error hold).
    Ended {
        error_hold: Option<String>,
    },
}

/// Where the bridge emits.
#[derive(Clone)]
pub(crate) struct BridgeSink {
    pub(crate) core: Arc<Mutex<SessionCore>>,
    pub(crate) events: Arc<EventPump>,
    pub(crate) on_run: RunHook,
    /// Main's workers or this session's pause changed (roster push, park
    /// re-check).
    pub(crate) on_shape: ShapeHook,
}

/// Told after main's workers or the session's run pause changed on the
/// core.
pub(crate) type ShapeHook = Arc<dyn Fn() + Send + Sync>;

/// What the shape watch reads: the session's run pause, and whether it is
/// main (only main has workers).
pub(crate) struct ShapeWatch {
    pub(crate) pause: Arc<RunPause>,
    pub(crate) shape: SessionShape,
}

/// A running bridge. Dropping it without [`EventBridge::stop`] cancels its
/// tasks too.
pub(crate) struct EventBridge {
    stream: AgentEventStream,
    /// The [`DurableView`]'s attachment, released with the bridge.
    durable: AttachedReplicatedState,
    cancel: CancelContext,
    tasks: Vec<JoinHandle<()>>,
}

impl Drop for EventBridge {
    fn drop(&mut self) {
        self.cancel.cancel(None);
        for task in &self.tasks {
            task.abort();
        }
        // The core keeps reading the durable view's last value.
        if let Err(error) = self.durable.dispose() {
            eprintln!("eukhe-daemon worker: releasing the shown conversation's durable view failed: {error}");
        }
    }
}

impl EventBridge {
    /// Resolves once every batch queued so far went through the listener.
    pub(crate) fn delivered(&self) -> impl Future<Output = ()> + Send + 'static {
        self.stream.delivered()
    }

    /// Attach to `conversation`'s events and durable view, install both on
    /// the core, and start the listener, the flush timer, the loop watch,
    /// the workers and pause watch, and the provider
    /// failover relay.
    ///
    /// # Errors
    ///
    /// The event stream, the durable view, or the inbox cannot be read.
    pub(crate) async fn start(
        harness: &Harness,
        conversation: &Conversation,
        provider_events: Option<tokio::sync::broadcast::Receiver<ProviderWireEvent>>,
        retry_policy: RetryPolicySource,
        shape: ShapeWatch,
        sink: BridgeSink,
    ) -> SessionResult<Self> {
        let conversation_id = conversation.id();
        let (cx, cancel) = with_cancel(&BACKGROUND_CONTEXT);
        let epoch = NEXT_EPOCH.fetch_add(1, Ordering::Relaxed);
        let stream = watch_events(harness, conversation_id, &cx).await?;
        let inbox = inbox_previews(harness, conversation_id, &cx).await?;
        let durable = conversation.view_state(&cx).await?;
        // The run-activity hook follows the event stream, so the stream's
        // own snapshot says whether its run start already went by.
        let run_started = stream.snapshot().run.is_some();
        let mut bridge = Self {
            stream,
            durable: durable.clone(),
            cancel,
            tasks: Vec::new(),
        };
        {
            let mut core = lock(&sink.core);
            core.view = Some(ShownView {
                epoch,
                translator: EventTranslator::new(bridge.stream.snapshot(), CoalesceMode::Coalesced)
                    .with_retry_policy(retry_policy),
                inbox,
                active: None,
                unknown_effects: Vec::new(),
                ran_effects: Vec::new(),
                loop_status: None,
                acceptance: Value::Null,
                workers: Vec::new(),
                paused: shape.pause.view().paused,
            });
            core.durable = Some(DurableView {
                harness: harness.clone(),
                state: durable,
            });
            crate::worker::emit_action_update_locked(&mut core, &sink.events);
        }
        if run_started {
            (sink.on_run)(RunChange::Started);
        }
        bridge.stream.start(listener(
            harness.clone(),
            epoch,
            conversation_id,
            sink.clone(),
        ))?;
        bridge
            .tasks
            .push(tokio::spawn(flush_loop(epoch, sink.clone())));
        bridge.tasks.push(tokio::spawn(effects_loop(
            harness.clone(),
            epoch,
            conversation_id,
            sink.clone(),
            cx.clone(),
        )));
        bridge.tasks.push(tokio::spawn(loop_loop(
            harness.clone(),
            epoch,
            conversation_id,
            sink.clone(),
            cx.clone(),
        )));
        bridge.tasks.push(tokio::spawn(acceptance_loop(
            harness.clone(),
            epoch,
            conversation_id,
            sink.clone(),
            cx.clone(),
        )));
        bridge.tasks.push(tokio::spawn(shape_loop(
            harness.clone(),
            epoch,
            conversation_id,
            shape,
            sink.clone(),
            cx,
        )));
        if let Some(events) = provider_events {
            bridge
                .tasks
                .push(tokio::spawn(provider_loop(epoch, events, sink)));
        }
        Ok(bridge)
    }

    /// Stop delivering events; the core keeps the last view.
    pub(crate) async fn stop(self) {
        self.cancel.cancel(None);
        for task in &self.tasks {
            task.abort();
        }
        self.stream.stop().await;
    }
}

fn listener(
    harness: Harness,
    epoch: u64,
    conversation_id: ConversationId,
    sink: BridgeSink,
) -> eukhe_durable::harness::AgentEventListener {
    Arc::new(move |batch: AgentEventBatch, cx: Context| {
        let harness = harness.clone();
        let sink = sink.clone();
        async move {
            let inbox_changed = batch
                .iter()
                .any(|event| matches!(event, AgentEvent::InboxUpdate { .. } | AgentEvent::Snapshot(_)));
            let inbox = if inbox_changed {
                match inbox_previews(&harness, conversation_id, &cx).await {
                    Ok(inbox) => Some(inbox),
                    Err(error) => {
                        eprintln!("eukhe-daemon worker: reading the inbox for the queue projection failed: {error}");
                        None
                    }
                }
            } else {
                None
            };
            apply_batch(&sink, epoch, &batch, inbox);
            Ok::<(), WatchListenerError>(())
        }
        .boxed()
    })
}

/// Translate one batch into wire events under the core lock. The queue
/// projection rides the frames it describes (TS #2063): a live pickup's
/// projection (its rows gone from the lanes, the action `preparing`) goes
/// out right before the delivered run's first frame, every later phase
/// change right after the frame that moved it, and whatever else changed
/// projects after the batch.
fn apply_batch(
    sink: &BridgeSink,
    epoch: u64,
    batch: &[AgentEvent],
    inbox: Option<Vec<QueuedInput>>,
) {
    let changes = {
        let mut core = lock(&sink.core);
        let Some(view) = core.view.as_mut().filter(|view| view.epoch == epoch) else {
            return;
        };
        let frames = view.translator.translate_batch(batch);
        // The stream, not the durable state which can be ahead of this batch,
        // tells whether disappearing rows were picked up or withdrawn.
        let run_live = view.translator.mirror().is_streaming();
        let armed = inbox
            .as_ref()
            .and_then(|inbox| armed_pickup(&view.inbox, inbox, run_live));
        let changes = run_changes(&frames);
        emit_batch(&mut core, &sink.events, frames, inbox, armed);
        changes
    };
    for change in changes {
        (sink.on_run)(change);
    }
}

/// Apply the inbox exactly once, before the pickup frame or after the last
/// frame. Only phase changes can affect the projection after that point.
fn emit_batch(
    core: &mut SessionCore,
    events: &EventPump,
    frames: Vec<SessionEvent>,
    inbox: Option<Vec<QueuedInput>>,
    armed: Option<SessionActionActive>,
) {
    let pickup = armed
        .as_ref()
        .map_or(frames.len(), |_| pickup_frame(&frames));
    let mut frames = frames.into_iter();
    emit_frames(core, events, frames.by_ref().take(pickup));
    if let Some(view) = &mut core.view {
        if let Some(inbox) = inbox {
            view.inbox = inbox;
        }
        if armed.is_some() {
            view.active = armed;
        }
    }
    crate::worker::emit_action_update_locked(core, events);
    emit_frames(core, events, frames);
}

fn emit_frames(
    core: &mut SessionCore,
    events: &EventPump,
    frames: impl Iterator<Item = SessionEvent>,
) {
    for frame in frames {
        let moved = core
            .view
            .as_mut()
            .is_some_and(|view| step_active(&mut view.active, &frame));
        crate::worker::emit_event_locked(core, events, frame);
        if moved {
            crate::worker::emit_action_update_locked(core, events);
        }
    }
}

/// The active action a batch's pickup arms (the strip's Starting row):
/// `preparing`, labeled with the compact text of the first row that left
/// the inbox (`before` -> `after`) while a run is live. Rows that
/// disappear with no run live were withdrawn (an abort), not picked up.
fn armed_pickup(
    before: &[QueuedInput],
    after: &[QueuedInput],
    run_live: bool,
) -> Option<SessionActionActive> {
    if !run_live {
        return None;
    }
    let picked = before
        .iter()
        .find(|row| !after.iter().any(|kept| kept.id == row.id))?;
    Some(SessionActionActive {
        kind: "turn".to_string(),
        phase: "preparing".to_string(),
        label: Some(crate::rlm_child_model::compact_rlm_text(&picked.text)),
    })
}

/// Where a live pickup projects: before the delivered run's `agent_start`
/// (a run's end starts the next run on its picked-up inputs in one
/// commit), else, for inputs placed into the running run at a tool
/// boundary, before their first user row.
fn pickup_frame(frames: &[SessionEvent]) -> usize {
    frames
        .iter()
        .rposition(|frame| matches!(frame, SessionEvent::AgentStart))
        .or_else(|| {
            frames
                .iter()
                .position(|frame| matches!(frame.message(), Some(AgentMessage::User(_))))
        })
        .unwrap_or(frames.len())
}

/// Move the active action by one wire frame: a run end clears it, the
/// delivered turn's first user row moves it to `committing`, its first
/// assistant frame to `running`; phases only advance. Answers whether it
/// moved.
fn step_active(active: &mut Option<SessionActionActive>, frame: &SessionEvent) -> bool {
    if matches!(frame, SessionEvent::AgentEnd { .. }) {
        return active.take().is_some();
    }
    let Some(active) = active.as_mut() else {
        return false;
    };
    let phase = match frame.message() {
        Some(AgentMessage::User(_)) => "committing",
        Some(AgentMessage::Assistant(_)) => "running",
        Some(
            AgentMessage::ToolResult(_)
            | AgentMessage::BashExecution(_)
            | AgentMessage::Custom(_)
            | AgentMessage::BranchSummary(_)
            | AgentMessage::CompactionSummary(_),
        )
        | None => return false,
    };
    if active.phase == "running" || active.phase == phase {
        return false;
    }
    phase.clone_into(&mut active.phase);
    true
}

/// The run boundaries one batch's wire frames carry, in order: a run's
/// start, an automatic retry, and its end with the pane's error hold (a
/// follow-up run may end one run and start the next in one batch).
fn run_changes(frames: &[SessionEvent]) -> Vec<RunChange> {
    frames
        .iter()
        .filter_map(|frame| match frame {
            SessionEvent::AgentStart => Some(RunChange::Started),
            SessionEvent::AutoRetryStart { .. } => Some(RunChange::RetryStarted),
            SessionEvent::AgentEnd { messages } => Some(RunChange::Ended {
                error_hold: crate::herdr::error_hold_message(messages),
            }),
            SessionEvent::TurnStart
            | SessionEvent::TurnEnd { .. }
            | SessionEvent::MessageStart { .. }
            | SessionEvent::MessageUpdate { .. }
            | SessionEvent::PromptProgress { .. }
            | SessionEvent::MessageEnd { .. }
            | SessionEvent::ToolExecutionStart { .. }
            | SessionEvent::ToolExecutionUpdate { .. }
            | SessionEvent::ToolExecutionEnd { .. }
            | SessionEvent::AutoRetryEnd { .. }
            | SessionEvent::CompactionStart { .. }
            | SessionEvent::CompactionSummaryDelta { .. }
            | SessionEvent::CompactionEnd { .. }
            | SessionEvent::SessionInfoChanged { .. }
            | SessionEvent::ServiceTierChanged { .. }
            | SessionEvent::SessionActionUpdate { .. }
            | SessionEvent::UnknownEffectsUpdate { .. }
            | SessionEvent::RanEffectsUpdate { .. }
            | SessionEvent::RunReport { .. }
            | SessionEvent::LoopUpdate { .. }
            | SessionEvent::BudgetUpdate { .. }
            | SessionEvent::PlanUsage { .. }
            | SessionEvent::CheckUpdate { .. }
            | SessionEvent::AcceptanceUpdate { .. }
            | SessionEvent::MemoryUpdate { .. }
            | SessionEvent::BashStart { .. }
            | SessionEvent::BashOutput { .. }
            | SessionEvent::BashEnd { .. }
            | SessionEvent::RefineComplete { .. }
            | SessionEvent::RefineFailed { .. }
            | SessionEvent::PythonSentAgentMessage { .. } => None,
        })
        .collect()
}

async fn flush_loop(epoch: u64, sink: BridgeSink) {
    let mut interval = tokio::time::interval(UPDATE_FLUSH_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        let mut core = lock(&sink.core);
        let Some(view) = core.view.as_mut().filter(|view| view.epoch == epoch) else {
            return;
        };
        if let Some(frame) = view.translator.flush() {
            crate::worker::emit_event_locked(&mut core, &sink.events, frame);
        }
    }
}

/// A watch stream, or `None` after logging why it is unavailable.
fn watch_or_log<T>(label: &str, result: SessionResult<T>) -> Option<T> {
    match result {
        Ok(updates) => Some(updates),
        Err(error) => {
            eprintln!("eukhe-daemon worker: {label} updates unavailable: {error}");
            None
        }
    }
}

/// The ledger of `conversation_id` onto the view, each change of its
/// unknown effects announced as `unknown_effects_update` and of its
/// irreversible effects that ran as `ran_effects_update` (an empty list at
/// the start announces nothing).
async fn effects_loop(
    harness: Harness,
    epoch: u64,
    conversation_id: ConversationId,
    sink: BridgeSink,
    cx: Context,
) {
    let unknown = watch_unknown_effects(&harness, conversation_id, &cx);
    let ran = watch_ran_effects(&harness, conversation_id, &cx);
    let Some(mut unknown) = watch_or_log("effect ledger", unknown) else {
        return;
    };
    let Some(mut ran) = watch_or_log("effect ledger", ran) else {
        return;
    };
    loop {
        let update = tokio::select! {
            Some(effects) = unknown.next() => Ledger::Unknown(effects),
            Some(effects) = ran.next() => Ledger::Ran(effects),
            else => return,
        };
        let mut core = lock(&sink.core);
        let Some(view) = core.view.as_mut().filter(|view| view.epoch == epoch) else {
            return;
        };
        let event = match update {
            Ledger::Unknown(effects) => {
                if view.unknown_effects == effects {
                    continue;
                }
                view.unknown_effects.clone_from(&effects);
                SessionEvent::UnknownEffectsUpdate { effects }
            }
            Ledger::Ran(effects) => {
                if view.ran_effects == effects {
                    continue;
                }
                view.ran_effects.clone_from(&effects);
                SessionEvent::RanEffectsUpdate { effects }
            }
        };
        crate::worker::emit_event_locked(&mut core, &sink.events, event);
    }
}

/// One list of the ledger, as its watch sent it.
enum Ledger {
    Unknown(Vec<UnknownEffect>),
    Ran(Vec<RanEffect>),
}

/// The loop of the shown conversation on the core (state `loop`): each
/// changed status lands on the view and goes out as `loop_update`.
async fn loop_loop(
    harness: Harness,
    epoch: u64,
    conversation_id: ConversationId,
    sink: BridgeSink,
    cx: Context,
) {
    let Some(mut updates) = watch_or_log(
        "loop",
        eukhe_core::durable::loop_mode::watch_loop_updates(&harness, conversation_id, &cx),
    ) else {
        return;
    };
    while let Some(status) = updates.next().await {
        let mut core = lock(&sink.core);
        let Some(view) = core.view.as_mut().filter(|view| view.epoch == epoch) else {
            return;
        };
        if view.loop_status.as_ref() == Some(&status) {
            continue;
        }
        view.loop_status = Some(status.clone());
        crate::worker::emit_event_locked(
            &mut core,
            &sink.events,
            SessionEvent::LoopUpdate { r#loop: status },
        );
    }
}

/// The conversation's acceptance on the core (state `acceptance`): each
/// change lands on the view and goes out as `acceptance_update`. A
/// conversation with no checks and no claim shows `Null` and says nothing.
async fn acceptance_loop(
    harness: Harness,
    epoch: u64,
    conversation_id: ConversationId,
    sink: BridgeSink,
    cx: Context,
) {
    let Some(mut updates) = watch_or_log(
        "acceptance",
        eukhe_core::durable::acceptance::watch_acceptance_updates(&harness, conversation_id, &cx),
    ) else {
        return;
    };
    while let Some(acceptance) = updates.next().await {
        let mut core = lock(&sink.core);
        let Some(view) = core.view.as_mut().filter(|view| view.epoch == epoch) else {
            return;
        };
        let wire = if acceptance.checks.is_empty() && !acceptance.claimed {
            Value::Null
        } else {
            json!(acceptance)
        };
        if view.acceptance == wire {
            continue;
        }
        view.acceptance = wire;
        crate::worker::emit_event_locked(
            &mut core,
            &sink.events,
            SessionEvent::AcceptanceUpdate { acceptance },
        );
    }
}

/// Main's workers and this session's run pause on the core (summary
/// `workers`, `isPaused`): each change lands on the view, then the shape
/// hook pushes the roster update (a worker's running, paused, idle or
/// stopped; this session paused or running) and re-checks the park (a
/// held paused run releases its kernel).
async fn shape_loop(
    harness: Harness,
    epoch: u64,
    conversation_id: ConversationId,
    shape: ShapeWatch,
    sink: BridgeSink,
    cx: Context,
) {
    let mut workers = match shape.shape {
        SessionShape::Main => watch_or_log("worker", watch_workers(&harness, conversation_id, &cx)),
        SessionShape::Single => None,
    };
    let mut pause = shape.pause.subscribe();
    loop {
        let next_workers = async {
            match workers.as_mut() {
                Some(updates) => updates.next().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            rows = next_workers => {
                let Some(rows) = rows else {
                    return;
                };
                let mut core = lock(&sink.core);
                let Some(view) = core.view.as_mut().filter(|view| view.epoch == epoch) else {
                    return;
                };
                view.workers = rows;
            }
            changed = pause.changed() => {
                if changed.is_err() {
                    return;
                }
                let paused = pause.borrow_and_update().paused;
                let mut core = lock(&sink.core);
                let Some(view) = core.view.as_mut().filter(|view| view.epoch == epoch) else {
                    return;
                };
                view.paused = paused;
            }
        }
        (sink.on_shape)();
    }
}

/// The session's provider runtime wire events (the backup-switch frames and
/// the serving server's prompt progress): translated under the core lock so
/// the parked update flush keeps stream order; a start also reports the
/// retry to the run hook. A stopped bridge's late events drop on the epoch
/// check.
async fn provider_loop(
    epoch: u64,
    mut events: tokio::sync::broadcast::Receiver<ProviderWireEvent>,
    sink: BridgeSink,
) {
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        };
        let changes = {
            let mut core = lock(&sink.core);
            let Some(view) = core.view.as_mut().filter(|view| view.epoch == epoch) else {
                return;
            };
            let mut frames = Vec::new();
            view.translator.provider_event(&event, &mut frames);
            let changes = run_changes(&frames);
            for frame in frames {
                crate::worker::emit_event_locked(&mut core, &sink.events, frame);
            }
            changes
        };
        for change in changes {
            (sink.on_run)(change);
        }
    }
}

/// The queued inputs of `conversation_id` with their preview texts, in
/// inbox order (writes excluded).
///
/// # Errors
///
/// The `pi.inbox` document cannot be read or decoded.
pub async fn inbox_previews(
    harness: &Harness,
    conversation_id: ConversationId,
    cx: &Context,
) -> SessionResult<Vec<QueuedInput>> {
    let Some(value) = harness.snapshot(&INBOX_DOC, conversation_id, cx).await? else {
        return Ok(Vec::new());
    };
    let state: InboxState = from_json(&JsonValue::Object(value)).map_err(SessionError::other)?;
    Ok(state
        .items
        .into_iter()
        .filter_map(|item| {
            let (mode, id, content, entry, origin) = match item {
                InboxItem::Steer {
                    id,
                    content,
                    entry,
                    origin,
                } => (QueuedMode::Steer, id, content, entry, origin),
                InboxItem::FollowUp {
                    id,
                    content,
                    entry,
                    origin,
                } => (QueuedMode::FollowUp, id, content, entry, origin),
                InboxItem::Write { .. } => return None,
            };
            Some(QueuedInput {
                id,
                mode,
                text: content_preview(&content),
                content,
                entry,
                origin,
                request: Some(resubmit_request(id)),
            })
        })
        .collect())
}

/// Abort the running turn of `conversation` and resolve once it is idle,
/// for a caller that then reads or moves the transcript (a manual
/// compaction, a tree move). The abort waits only for the work it stopped;
/// the idle wait also waits out a run the abort started (a withdrawn child
/// report submitted again).
///
/// # Errors
///
/// The abort or the idle wait fails (the Harness is closed).
pub(crate) async fn stop_turn(conversation: &Conversation, cx: &Context) -> SessionResult<()> {
    conversation
        .abort(ConversationAbortOptions::default(), cx)
        .await?;
    conversation.wait_for_idle(cx).await
}

/// Submit `inputs` (queued inputs an abort withdrew) on `conversation`
/// again, in order, in their lanes.
///
/// # Errors
///
/// The first failed admission.
pub(crate) async fn resubmit_queued(
    conversation: &Conversation,
    inputs: Vec<QueuedInput>,
    cx: &Context,
) -> SessionResult<()> {
    for input in inputs {
        conversation
            .submit(
                InputSubmissionDraft {
                    request_id: None,
                    content: input.content,
                    when_busy: Some(input.mode.into()),
                    origin: input.origin,
                    entry: input.entry,
                },
                cx,
            )
            .await?;
    }
    Ok(())
}

/// The queue-strip text of one input: its non-empty text blocks joined; an
/// image-only input (an empty text block, then the images) previews as
/// `[image]`.
pub(crate) fn content_preview(content: &UserContent) -> String {
    match content {
        UserContent::Text(text) => text.clone(),
        UserContent::Blocks(blocks) => {
            let mut fallback = "";
            let texts = blocks.iter().filter_map(|block| match block {
                UserContentBlock::Text(text) => {
                    (!text.text.is_empty()).then_some(text.text.as_ref())
                }
                UserContentBlock::Image(_) => {
                    fallback = "[image]";
                    None
                }
            });
            crate::types::join_parts(texts, '\n').unwrap_or_else(|| fallback.to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use eukhe_types::daemon::{QueuedItem, SessionActionSnapshot};
    use serde_json::json;

    use super::*;

    fn queued(id: u64, mode: QueuedMode, text: &str) -> QueuedInput {
        QueuedInput {
            id: SubmissionId::from_number(id),
            mode,
            text: text.to_owned(),
            content: UserContent::Text(text.to_owned()),
            entry: None,
            origin: InputOrigin::User,
            request: None,
        }
    }

    fn message_frame(kind: &str, role: &str) -> SessionEvent {
        let message = match role {
            "assistant" => json!({
                "role": "assistant", "content": [], "api": "a", "provider": "p", "model": "m",
                "usage": {
                    "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 0,
                    "cost": { "input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0, "total": 0 },
                },
                "stopReason": "stop", "timestamp": 0,
            }),
            "toolResult" => json!({
                "role": "toolResult", "toolCallId": "c", "toolName": "t", "content": [],
                "isError": false, "timestamp": 0,
            }),
            _ => json!({ "role": role, "content": "", "timestamp": 0 }),
        };
        serde_json::from_value(json!({ "type": kind, "message": message })).expect("frame")
    }

    fn agent_end() -> SessionEvent {
        SessionEvent::AgentEnd {
            messages: Vec::new(),
        }
    }

    fn active(phase: &str, label: &str) -> SessionActionActive {
        SessionActionActive {
            kind: "turn".to_owned(),
            phase: phase.to_owned(),
            label: Some(label.to_owned()),
        }
    }

    fn emitted(
        current: Option<SessionActionActive>,
        frames: Vec<SessionEvent>,
        armed: Option<SessionActionActive>,
    ) -> Vec<SessionEvent> {
        let inbox = vec![queued(1, QueuedMode::Steer, "waiting")];
        let mut core = crate::worker::summary::tests::core_with(inbox, vec![], vec![]);
        core.view.as_mut().expect("shown view").active = current;
        let events = EventPump::new();
        crate::worker::emit_action_update_locked(&mut core, &events);
        let mut received = events.subscribe();
        emit_batch(&mut core, &events, frames, Some(vec![]), armed);
        crate::worker::tests::drain(&mut received)
            .into_iter()
            .map(|value| serde_json::from_value(value).expect("session event"))
            .collect()
    }

    fn projection(active: Option<SessionActionActive>, steering: Vec<QueuedItem>) -> SessionEvent {
        SessionEvent::SessionActionUpdate {
            actions: SessionActionSnapshot {
                queued_count: u32::try_from(steering.len()).expect("queue size"),
                steering,
                follow_ups: vec![],
                active,
            },
        }
    }

    fn waiting() -> Vec<QueuedItem> {
        vec![QueuedItem {
            text: "waiting".to_owned(),
            origin: InputOrigin::User,
        }]
    }

    /// TS #2063's ladder, projected where a client renders it: a run's end
    /// starts the follow-up's run in one commit, and the pickup projects
    /// `preparing` (lanes already without the row, compact label) right
    /// before the delivered run's `agent_start`, `committing` right after
    /// its user row, `running` right after its first assistant frame, and
    /// the run end clears it. Phases only advance.
    #[test]
    fn the_active_action_walks_the_phase_ladder_at_its_frames() {
        let before = [queued(7, QueuedMode::FollowUp, "please  do the thing")];
        let armed = armed_pickup(&before, &[], true);
        assert_eq!(armed, Some(active("preparing", "please do the thing")));
        let pickup = [
            message_frame("message_end", "assistant"),
            SessionEvent::TurnEnd {
                answer: None,
                error: None,
            },
            agent_end(),
            SessionEvent::AgentStart,
            SessionEvent::TurnStart,
            message_frame("message_start", "user"),
            message_frame("message_end", "user"),
        ];
        let committing = Some(active("committing", "please do the thing"));
        let actual = emitted(None, pickup.to_vec(), armed.clone());
        let [answer, turn_end, run_end, run_start, turn_start, user_start, user_end] = pickup;
        assert_eq!(
            actual,
            [
                answer,
                turn_end,
                run_end,
                projection(armed, vec![]),
                run_start,
                turn_start,
                user_start,
                projection(committing.clone(), vec![]),
                user_end,
            ]
        );

        // The first assistant frame runs it; a later user row never moves
        // it back.
        let streaming = [
            message_frame("message_start", "assistant"),
            message_frame("message_end", "user"),
        ];
        let running = Some(active("running", "please do the thing"));
        let actual = emitted(committing, streaming.to_vec(), None);
        let [assistant, user] = streaming;
        assert_eq!(
            actual,
            [
                assistant,
                projection(running.clone(), waiting()),
                user,
                projection(running.clone(), vec![]),
            ]
        );

        // The run end clears it before the inbox changes.
        assert_eq!(
            emitted(running, vec![agent_end()], None),
            [
                agent_end(),
                projection(None, waiting()),
                projection(None, vec![])
            ],
        );
    }

    /// Steers placed into the running run at a tool boundary start no run:
    /// their pickup projects right before their first user row.
    #[test]
    fn a_mid_run_pickup_projects_before_its_first_user_row() {
        let armed = Some(active("preparing", "steer"));
        let frames = [
            SessionEvent::ToolExecutionEnd {
                tool_call_id: "c".to_owned(),
                tool_name: "t".to_owned(),
                result: eukhe_types::daemon::ToolOutput {
                    content: Vec::new(),
                    details: None,
                },
                is_error: false,
            },
            message_frame("message_end", "toolResult"),
            message_frame("message_start", "user"),
        ];
        let committing = Some(active("committing", "steer"));
        let actual = emitted(None, frames.to_vec(), armed.clone());
        let [tool, result, user] = frames;
        assert_eq!(
            actual,
            [
                tool,
                result,
                projection(armed, vec![]),
                user,
                projection(committing, vec![]),
            ]
        );
    }

    /// A withdrawal is not a pickup: rows that disappear while no run is
    /// live (an abort withdrew them) never arm the action, and the lanes
    /// update after the batch's frames.
    #[test]
    fn a_withdrawal_without_a_live_run_never_arms() {
        let before = [queued(1, QueuedMode::FollowUp, "x")];
        assert_eq!(armed_pickup(&before, &[], false), None);
        assert_eq!(armed_pickup(&before, &before, true), None);
        assert_eq!(
            emitted(None, vec![agent_end()], None),
            [agent_end(), projection(None, vec![])],
        );
    }

    /// The label caps like TS `compactRlmText(text, 160)`.
    #[test]
    fn the_active_label_caps_at_160_chars() {
        let long = "word ".repeat(60);
        let armed = armed_pickup(&[queued(1, QueuedMode::Steer, &long)], &[], true).expect("armed");
        let label = armed.label.expect("label");
        assert_eq!(label.chars().count(), 160);
        assert!(label.ends_with("..."));
    }

    /// The run boundaries: an automatic retry frame is a `RetryStarted`
    /// (the pane reporter's retry hold clear), beside the run's start and
    /// end.
    #[test]
    fn run_changes_carry_the_retry_boundary() {
        let changes = run_changes(&[
            SessionEvent::AgentStart,
            SessionEvent::AutoRetryStart {
                attempt: 1,
                max_attempts: None,
                delay_ms: 0,
                error_message: "e".to_owned(),
                failover: None,
            },
            agent_end(),
        ]);
        assert_eq!(
            changes,
            vec![
                RunChange::Started,
                RunChange::RetryStarted,
                RunChange::Ended { error_hold: None },
            ]
        );
    }
}
