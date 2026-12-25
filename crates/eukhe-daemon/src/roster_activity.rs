use std::sync::Arc;

use crate::worker::{EventPump, OutboundFrame};

/// Disables the worker's roster pushes (tests and local harness runs that
/// spin workers without a supervisor).
pub(crate) const ROSTER_PUSH_DISABLE_ENV: &str = "EUKHE_WORKER_DISABLE_ROSTER_PUSH";

/// The session event types that trigger a roster flush (TS
/// `ROSTER_SESSION_EVENT_TRIGGERS`, daemon-mode.ts): each edge moves a
/// summary field the roster consumers render. `thinking_level_changed` has
/// no Rust frame yet; it stays listed so the feed wires the moment the
/// frame exists.
pub(crate) const ROSTER_SESSION_EVENT_TRIGGERS: &[&str] = &[
  "turn_start",
  "turn_end",
  "bash_start",
  "bash_end",
  "compaction_start",
  "compaction_end",
  "auto_retry_start",
  "auto_retry_end",
  "tool_execution_start",
  "tool_execution_end",
  "message_end",
  "session_action_update",
  "session_info_changed",
  "thinking_level_changed",
];

/// The session event types that show the session still makes progress
/// without moving a rendered flag: streamed tokens, a running tool's
/// output, a local server's prompt progress. They push at most once per
/// [`PROGRESS_PUSH_INTERVAL`] since the last push, so the supervisor's
/// `lastHeardFromAt` for a long stream or a chatty tool keeps moving and a
/// quiet agent stands out.
pub(crate) const ROSTER_PROGRESS_EVENTS: &[&str] =
  &["message_update", "tool_execution_update", "prompt_progress"];

/// The least time between two roster pushes a progress frame starts.
pub(crate) const PROGRESS_PUSH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// What one broadcast frame asks of the roster feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RosterTrigger {
  /// A rendered field moved: push now.
  Edge,
  /// The session made progress: push when the last push is older than
  /// [`PROGRESS_PUSH_INTERVAL`].
  Progress,
  /// Nothing the roster shows.
  Silent,
}

/// What one broadcast frame asks of the roster feed (TS
/// `observeRosterEvent`: session events by event type, plus the
/// `session_closed`/`session_replaced` payload tags, which the worker
/// frames as session events; the progress class is eukhe's).
pub(crate) fn frame_roster_trigger(frame: &OutboundFrame) -> RosterTrigger {
  #[derive(serde::Deserialize)]
  struct Envelope<'a> {
    #[serde(rename = "type", borrow)]
    kind: &'a str,
    #[serde(borrow, default)]
    event: Option<EventType<'a>>,
  }
  #[derive(serde::Deserialize)]
  struct EventType<'a> {
    #[serde(rename = "type", borrow)]
    kind: &'a str,
  }
  if frame.outbound_type != crate::worker::OutboundType::SessionEvent {
    return RosterTrigger::Silent;
  }
  // The payload is parsed only for session-event frames, so a
  // non-trigger frame costs one discriminant check.
  if let Ok(envelope) = serde_json::from_slice::<Envelope>(&frame.payload) {
    match (envelope.kind, envelope.event) {
      ("session_closed" | "session_replaced", _) => RosterTrigger::Edge,
      (_, Some(event)) if ROSTER_SESSION_EVENT_TRIGGERS.contains(&event.kind) => {
        RosterTrigger::Edge
      }
      (_, Some(event)) if ROSTER_PROGRESS_EVENTS.contains(&event.kind) => RosterTrigger::Progress,
      (_, Some(_) | None) => RosterTrigger::Silent,
    }
  } else {
    RosterTrigger::Silent
  }
}

/// The coalescing roster push queue (TS `scheduleRosterFlush`): every
/// producer — the turn runner's busy flips and the pump watcher — sets one
/// pending flag, and the single consumer composes the summary fresh at
/// flush time, so one `worker_roster_delta` ships the latest state no
/// matter how the requests interleaved. The summary composes fresh at
/// flush time, never at enqueue time: a late flush reads the worker's
/// current flags instead of replaying a stale snapshot. The pending flag
/// bounds the backlog at one request by construction — a stalled
/// supervisor (each request carries its own deadline) delays pushes but
/// never lets them accumulate.
pub(crate) struct RosterPushQueue {
  inner: Option<Arc<PushState>>,
}

/// The shared hand-off: one pending flag (the whole backlog) and the
/// notify that wakes the consumer when the flag turns true.
struct PushState {
  notify: tokio::sync::Notify,
  pending: std::sync::atomic::AtomicBool,
}

impl Clone for RosterPushQueue {
  fn clone(&self) -> Self {
    Self {
      inner: self.inner.clone(),
    }
  }
}

impl RosterPushQueue {
  /// The queue with no consumer: pushes are no-ops (no supervisor
  /// endpoint, or [`ROSTER_PUSH_DISABLE_ENV`]).
  pub(crate) fn disabled() -> Self {
    Self { inner: None }
  }

  /// Enqueue one flush request (the TS `scheduleRosterFlush` arm of
  /// every trigger): the first request of a burst wakes the consumer,
  /// every later one only keeps the flag set.
  pub(crate) fn push(&self) {
    let Some(state) = &self.inner else {
      return;
    };
    if !state
      .pending
      .swap(true, std::sync::atomic::Ordering::SeqCst)
    {
      state.notify.notify_one();
    }
  }

  /// Spawn the flush consumer: the one task that composes summaries and
  /// ships them as `worker_roster_delta` commands over the supervisor
  /// link. Flushes serialize here, so a wedged supervisor delays pushes
  /// but never reorders them.
  pub(crate) fn spawn(context: crate::worker::RosterPushContext) -> Self {
    if std::env::var_os(ROSTER_PUSH_DISABLE_ENV).is_some()
      || context.worker_token.is_empty()
      || context.roster_link.socket_path().as_os_str().is_empty()
    {
      return Self::disabled();
    }
    let state = Arc::new(PushState {
      notify: tokio::sync::Notify::new(),
      pending: std::sync::atomic::AtomicBool::new(false),
    });
    let consumer = Arc::clone(&state);
    tokio::spawn(async move {
      loop {
        consumer.notify.notified().await;
        consumer
          .pending
          .store(false, std::sync::atomic::Ordering::SeqCst);
        crate::worker::push_roster_delta(&context).await;
      }
    });
    Self { inner: Some(state) }
  }
}

/// The pump watcher (TS `observeRosterEvent`): every edge frame that
/// flows through the worker's event pump enqueues a flush request, and a
/// progress frame does when the last request is older than
/// [`PROGRESS_PUSH_INTERVAL`]. The watcher owns a receiver on the pump's
/// broadcast, so it ends with the worker's process (a worker serves one
/// session for its lifetime).
pub(crate) fn spawn_roster_activity_watch(events: &Arc<EventPump>, queue: RosterPushQueue) {
  if queue.inner.is_none() {
    return;
  }
  let mut frames = events.subscribe();
  tokio::spawn(async move {
    let mut last_push: Option<std::time::Instant> = None;
    loop {
      let wanted = match frames.recv().await {
        Ok(frame) => match frame_roster_trigger(&frame) {
          RosterTrigger::Edge => true,
          RosterTrigger::Progress => {
            last_push.is_none_or(|at| at.elapsed() >= PROGRESS_PUSH_INTERVAL)
          }
          RosterTrigger::Silent => false,
        },
        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
      };
      if wanted {
        last_push = Some(std::time::Instant::now());
        queue.push();
      }
    }
  });
}

/// The job-table watcher: the session's `waitingOn` moves when a job
/// starts, detaches, or ends, mid-turn as well, and no session event marks
/// those edges, so every move of the job table's pulse enqueues a flush
/// request. The watcher ends with the table (its session closed or
/// replaced).
pub(crate) fn spawn_job_pulse_watch(
  pulse: tokio::sync::watch::Receiver<u64>,
  queue: RosterPushQueue,
) {
  if queue.inner.is_none() {
    return;
  }
  tokio::spawn(forward_pulses(pulse, move || queue.push()));
}

/// Calls `push` once per observed move of `pulse` (moves that land
/// between two observations coalesce) until its sender is gone.
async fn forward_pulses(mut pulse: tokio::sync::watch::Receiver<u64>, push: impl Fn()) {
  while pulse.changed().await.is_ok() {
    push();
  }
}

#[cfg(test)]
#[path = "roster_activity_tests.rs"]
mod tests;
