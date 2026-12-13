//! One streamed request with durable throttled partials (TS
//! `streamResponse`).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eukhe_chord::context::{with_context_value, AbortController, AbortSignal, Context};
use eukhe_chord::json::{to_json, JsonValue};
use eukhe_types::pi_ai::{
    AssistantMessage, AssistantMessageEvent, Context as PiContext, Message, Model, Partial,
};
use futures::StreamExt;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::Duration;

use super::{live_generation, GenerationInput, RequestHistory, Runtime, MONITOR_HISTORY};
use crate::harness::json::assign_json;
use crate::harness::live::LIVE_DOC;
use crate::harness::types::{GenerationHooks, ResponseMonitor, ReviewResponse};
use crate::session::{SessionError, SessionResult};
use crate::types::EntryDraft;

#[derive(Default)]
pub(super) struct Monitors(Vec<ResponseMonitor>);

impl Monitors {
    pub(super) async fn open(
        history: &Arc<RequestHistory>,
        input: GenerationInput,
        cx: &Context,
    ) -> SessionResult<Self> {
        let runtime = &history.runtime;
        let feedback = match input.feedback {
            Some(id) => {
                let view = history.view(cx).await?;
                match view.entries.iter().rev().find(|entry| entry.id == id) {
                    Some(entry) => Some(Arc::clone(entry)),
                    // A compaction may have moved the feedback outside the active range.
                    None => runtime.entry(id, cx).await?.map(Arc::new),
                }
            }
            None => None,
        };
        let cx = with_context_value(&MONITOR_HISTORY, Arc::clone(history), cx);
        let mut pending = Vec::new();
        runtime
            .hooks()
            .each_required(
                |hooks: &GenerationHooks| hooks.monitor_response.clone(),
                |open| {
                    pending.push(open(feedback.as_deref(), &cx));
                    std::future::ready(Ok(()))
                },
            )
            .await?;
        let mut monitors = Vec::new();
        for open in pending {
            if let Some(monitor) = open.await? {
                monitors.push(monitor);
            }
        }
        Ok(Self(monitors))
    }

    fn check(&mut self, update: &AssistantMessageEvent) -> SessionResult<Option<EntryDraft>> {
        for check in self
            .0
            .iter_mut()
            .filter_map(|monitor| monitor.interrupt.as_mut())
        {
            if let Some(feedback) = check(update)? {
                return Ok(Some(feedback));
            }
        }
        Ok(None)
    }

    pub(super) async fn decide(
        &self,
        runtime: &Runtime,
        message: &AssistantMessage,
        select: fn(&ResponseMonitor) -> Option<&ReviewResponse>,
    ) -> SessionResult<Option<EntryDraft>> {
        for review in self.0.iter().filter_map(select) {
            let signal = runtime.signal();
            let warning = tokio::select! {
                biased;
                reason = signal.cancelled() => return Err(SessionError::Aborted(reason)),
                result = review(message) => result?,
            };
            if warning.is_some() {
                return Ok(warning);
            }
        }
        Ok(None)
    }
}

struct ThrottleState {
    /// The stream's live partial when it changed since the last commit.
    pending: Option<Partial>,
    timer: Option<JoinHandle<()>>,
    /// Settles with the commit in flight; absent when none is.
    in_flight: Option<oneshot::Receiver<SessionResult<()>>>,
    stopped: bool,
}

/// Partials commit as trailing writes at most every `interval` with one
/// commit in flight.
#[derive(Clone)]
struct Throttle {
    state: Arc<Mutex<ThrottleState>>,
    runtime: Runtime,
    cx: Context,
    attempt: u64,
    interval: Duration,
}

impl Throttle {
    fn lock(&self) -> MutexGuard<'_, ThrottleState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Start the timer unless one runs or a commit is in flight.
    fn arm(&self, state: &mut ThrottleState) {
        if state.timer.is_none() && state.in_flight.is_none() {
            let throttle = self.clone();
            let interval = self.interval;
            state.timer = Some(tokio::spawn(async move {
                tokio::time::sleep(interval).await;
                throttle.flush();
            }));
        }
    }

    fn flush(&self) {
        let mut state = self.lock();
        state.timer = None;
        let partial = state.pending.take();
        let Some(partial) = partial else {
            return;
        };
        if state.stopped {
            return;
        }
        // Copy synchronously (TS `copyJson(partial, { omitUndefinedProperties: true })`).
        let message = to_json(&partial).map_err(SessionError::from);
        let (sender, receiver) = oneshot::channel();
        state.in_flight = Some(receiver);
        drop(state);
        let throttle = self.clone();
        tokio::spawn(async move {
            let result = match message {
                Ok(message) => throttle.commit(message).await,
                Err(error) => Err(error),
            };
            // Rejections after an abort mark or close are expected; the
            // committed state stays consistent.
            let result = match result {
                Err(error) if !throttle.runtime.signal().aborted() => {
                    throttle.runtime.report(error)
                }
                Ok(()) | Err(_) => Ok(()),
            };
            let _ = sender.send(result);
            let mut state = throttle.lock();
            state.in_flight = None;
            if state.pending.is_some() && !state.stopped {
                let interval = throttle.interval;
                let next = throttle.clone();
                state.timer = Some(tokio::spawn(async move {
                    tokio::time::sleep(interval).await;
                    next.flush();
                }));
            }
        });
    }

    async fn commit(&self, message: JsonValue) -> SessionResult<()> {
        let conversation_id = self.runtime.conversation_id();
        let attempt = self.attempt;
        self.runtime
            .commit(
                move |tx, _current| async move {
                    let live = tx.doc(&LIVE_DOC, conversation_id).await?;
                    if live.get("generation")?.is_none() {
                        live.set("generation", to_json(&live_generation(attempt))?)?;
                    }
                    assign_json(&live.child("generation")?, "message", &message)?;
                    Ok(None)
                },
                &self.cx,
            )
            .await
    }

    /// Stop the throttle and await the commit in flight, so no stale partial
    /// lands after the outcome.
    async fn stop(&self) -> SessionResult<()> {
        let in_flight = {
            let mut state = self.lock();
            state.stopped = true;
            if let Some(timer) = state.timer.take() {
                timer.abort();
            }
            state.in_flight.take()
        };
        match in_flight {
            // A dropped sender means the commit task was cancelled with the runtime.
            Some(in_flight) => in_flight.await.unwrap_or(Ok(())),
            None => Ok(()),
        }
    }
}

/// Stops the throttle when the request ends early (TS `finally`): a dropped
/// request must not leave a timer committing partials.
struct StopOnDrop(Throttle);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.stopped = true;
        if let Some(timer) = state.timer.take() {
            timer.abort();
        }
    }
}

/// The provider context of a request over `messages`: the system prompt and
/// the tool loadout travel as positional system messages, so the context
/// sets neither.
pub(super) fn request_context(messages: Vec<Message>) -> PiContext {
    PiContext {
        system_prompt: None,
        messages,
        tools: None,
    }
}

/// Stream one request and return the terminal message. Partials commit as
/// trailing writes at most every `progress.partial_interval_ms` (default
/// 100 ms) with one commit in flight; the end stops the throttle and awaits
/// that commit, so no stale partial lands after the outcome.
pub(super) async fn stream_response(
    runtime: &Runtime,
    model: &Model,
    messages: Vec<Message>,
    mut options: eukhe_ai::types::SimpleStreamOptions,
    attempt: u64,
    monitors: &mut Monitors,
    cx: &Context,
) -> SessionResult<(AssistantMessage, Option<EntryDraft>)> {
    let interval = runtime.settings().progress.partial_interval_ms;
    let throttle = Throttle {
        state: Arc::new(Mutex::new(ThrottleState {
            pending: None,
            timer: None,
            in_flight: None,
            stopped: false,
        })),
        runtime: runtime.clone(),
        cx: cx.clone(),
        attempt,
        interval: Duration::from_secs_f64(interval.max(0.0) / 1000.0),
    };
    let _guard = StopOnDrop(throttle.clone());
    // Cancel only this send. The invocation signal still owns cancellation
    // of the generation and wins over a concurrent correction.
    let stopper = monitors
        .0
        .iter()
        .any(|monitor| monitor.interrupt.is_some())
        .then(AbortController::new);
    if let Some(stopper) = &stopper {
        options.stream.request.signal =
            Some(AbortSignal::any(&[runtime.signal(), stopper.signal()]));
    }
    let mut interruption = None;
    let events = runtime
        .models()
        .stream_simple(model, request_context(messages), options.into());
    let mut iter = events.events();
    while let Some(event) = iter.next().await {
        // A partial without content, such as pi-ai's opening `start` event,
        // shows nothing; a deferred response never gets past it, so it never
        // leaves a partial.
        let Some(partial) = event.partial() else {
            continue;
        };
        if let Some(stopper) = &stopper {
            let decision = monitors.check(&event);
            if !matches!(decision, Ok(None)) {
                stopper.abort(None);
                interruption = decision?;
                break;
            }
        }
        if partial.read(|partial| partial.content.is_empty()) {
            continue;
        }
        let mut state = throttle.lock();
        state.pending = Some(partial.clone());
        throttle.arm(&mut state);
    }
    // The provider settles any budget reservation before its terminal
    // event. Never dispatch the correction while that spend is outstanding.
    throttle.stop().await?;
    let message = events.result().await;
    Ok((message, interruption))
}
