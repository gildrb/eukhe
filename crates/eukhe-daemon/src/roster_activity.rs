use std::sync::Arc;

use crate::worker::{EventPump, OutboundFrame};

pub(crate) const ROSTER_PUSH_DISABLE_ENV: &str = "EUKHE_WORKER_DISABLE_ROSTER_PUSH";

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

pub(crate) const ROSTER_PROGRESS_EVENTS: &[&str] =
  &["message_update", "tool_execution_update", "prompt_progress"];

pub(crate) const PROGRESS_PUSH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RosterTrigger {
  Edge,
  Progress,
  Silent,
}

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

pub(crate) struct RosterPushQueue {
  inner: Option<Arc<PushState>>,
}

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
  pub(crate) fn disabled() -> Self {
    Self { inner: None }
  }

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

pub(crate) fn spawn_job_pulse_watch(
  pulse: tokio::sync::watch::Receiver<u64>,
  queue: RosterPushQueue,
) {
  if queue.inner.is_none() {
    return;
  }
  tokio::spawn(forward_pulses(pulse, move || queue.push()));
}

async fn forward_pulses(mut pulse: tokio::sync::watch::Receiver<u64>, push: impl Fn()) {
  while pulse.changed().await.is_ok() {
    push();
  }
}

#[cfg(test)]
#[path = "roster_activity_tests.rs"]
mod tests;
