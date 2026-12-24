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
  match serde_json::from_slice::<Envelope>(&frame.payload) {
    Ok(envelope) => match (envelope.kind, envelope.event) {
      ("session_closed" | "session_replaced", _) => RosterTrigger::Edge,
      (_, Some(event)) if ROSTER_SESSION_EVENT_TRIGGERS.contains(&event.kind) => {
        RosterTrigger::Edge
      }
      (_, Some(event)) if ROSTER_PROGRESS_EVENTS.contains(&event.kind) => RosterTrigger::Progress,
      (_, Some(_) | None) => RosterTrigger::Silent,
    },
    Err(_) => RosterTrigger::Silent,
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
mod tests {
  use super::*;
  use crate::supervisor_link::SupervisorLink;
  use serde_json::json;
  use serde_json::Value;
  use std::sync::Mutex;
  use std::time::Duration;

  fn session_event_frame(event: &serde_json::Value) -> OutboundFrame {
    let payload = json!({
        "type": "session_event",
        "activeSessionId": "session-1",
        "event": event,
    });
    OutboundFrame::session_event(serde_json::to_vec(&payload).unwrap())
  }

  #[test]
  fn every_frame_kind_maps_to_its_trigger() {
    let mut cases: Vec<(String, OutboundFrame, RosterTrigger)> = Vec::new();
    for event_type in ROSTER_SESSION_EVENT_TRIGGERS {
      cases.push((
        (*event_type).to_string(),
        session_event_frame(&json!({ "type": event_type })),
        RosterTrigger::Edge,
      ));
    }
    for event_type in ROSTER_PROGRESS_EVENTS {
      cases.push((
        (*event_type).to_string(),
        session_event_frame(&json!({ "type": event_type })),
        RosterTrigger::Progress,
      ));
    }
    for event_type in [
      "message_start",
      "agent_start",
      "agent_end",
      "loop_update",
      "python_sent_agent_message",
    ] {
      cases.push((
        event_type.to_string(),
        session_event_frame(&json!({ "type": event_type })),
        RosterTrigger::Silent,
      ));
    }
    let side_question_payload = serde_json::to_vec(&json!({
        "type": "side_question_event",
        "activeSessionId": "s",
        "event": { "type": "message_end" },
    }))
    .unwrap();
    cases.push((
      "side_question_event".to_string(),
      OutboundFrame::side_question_event(side_question_payload),
      RosterTrigger::Silent,
    ));
    for kind in ["session_closed", "session_replaced"] {
      let payload = serde_json::to_vec(&json!({ "type": kind, "activeSessionId": "s" })).unwrap();
      cases.push((
        kind.to_string(),
        OutboundFrame::session_event(payload),
        RosterTrigger::Edge,
      ));
    }
    let actual: Vec<(&str, RosterTrigger)> = cases
      .iter()
      .map(|(name, frame, _)| (name.as_str(), frame_roster_trigger(frame)))
      .collect();
    let expected: Vec<(&str, RosterTrigger)> = cases
      .iter()
      .map(|(name, _, trigger)| (name.as_str(), *trigger))
      .collect();
    assert_eq!(actual, expected);
  }

  #[test]
  fn the_disabled_queue_never_pushes() {
    let queue = RosterPushQueue::disabled();
    queue.push();
  }

  #[tokio::test]
  async fn a_job_pulse_move_asks_for_a_flush() {
    let (pulse, receiver) = tokio::sync::watch::channel(0u64);
    let (sender, mut flushes) = tokio::sync::mpsc::unbounded_channel();
    let watcher = tokio::spawn(forward_pulses(receiver, move || {
      let _ = sender.send(());
    }));
    pulse.send_replace(1);
    assert_eq!(flushes.recv().await, Some(()));
    pulse.send_replace(2);
    assert_eq!(flushes.recv().await, Some(()));
    drop(pulse);
    watcher.await.expect("the watcher ends with the table");
    assert_eq!(flushes.recv().await, None);
  }

  #[tokio::test]
  async fn a_burst_collapses_behind_a_slow_supervisor() {
    let dir = tempfile::TempDir::new().unwrap();
    let socket = dir.path().join("sup.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let recorded = Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = Arc::clone(&recorded);
    let server = tokio::spawn(async move {
      use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
      loop {
        let Ok((stream, _)) = listener.accept().await else {
          break;
        };
        let sink = Arc::clone(&sink);
        tokio::spawn(async move {
          let (reader, mut writer) = stream.into_split();
          writer
            .write_all(
              br#"{"type":"daemon_hello"}
"#,
            )
            .await
            .unwrap();
          let mut lines = BufReader::new(reader);
          loop {
            let mut line = String::new();
            if lines.read_line(&mut line).await.unwrap_or(0) == 0 {
              return;
            }
            if line.trim().is_empty() {
              continue;
            }
            let Ok(request) = serde_json::from_str::<Value>(line.trim()) else {
              continue;
            };
            tokio::time::sleep(Duration::from_millis(400)).await;
            sink
              .lock()
              .unwrap()
              .push(request["command"]["summary"].clone());
            let response = serde_json::to_string(&crate::protocol::response_line(
              &crate::protocol::response_success(
                request["id"].as_str(),
                "worker_roster_delta",
                None,
              ),
            ))
            .unwrap();
            writer.write_all(response.as_bytes()).await.unwrap();
            writer.write_all(b"\n").await.unwrap();
          }
        });
      }
    });
    let queue = RosterPushQueue::spawn(crate::worker::RosterPushContext {
      core: Arc::new(Mutex::new(crate::worker::SessionCore::test_core(
        "/tmp".to_string(),
      ))),
      session: crate::worker::SessionSlot::default(),
      user_bash: Arc::new(crate::user_bash::UserBash::new()),
      roster_link: Arc::new(SupervisorLink::new(socket)),
      worker_token: "token".to_string(),
      worker_instance_id: "instance".to_string(),
      roster_delta_sequence: Arc::new(std::sync::atomic::AtomicU64::new(0)),
    });
    for _ in 0..50 {
      queue.push();
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    let summaries = recorded.lock().unwrap().clone();
    assert!(
      !summaries.is_empty(),
      "the queue never flushed behind the slow supervisor"
    );
    assert!(
      summaries.len() <= 3,
      "the burst did not collapse behind the slow supervisor: {} flushes",
      summaries.len()
    );
    assert_eq!(
      summaries.last().cloned().unwrap_or(Value::Null)["activity"],
      json!("idle"),
      "the flush composed a stale or wrong state: {summaries:?}"
    );
    server.abort();
  }
}
