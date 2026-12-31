use super::*;
use crate::supervisor_link::SupervisorLink;
use crate::worker::OutboundType;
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
  OutboundFrame::new(
    serde_json::to_vec(&payload).unwrap(),
    OutboundType::SessionEvent,
    "session-1".into(),
  )
}

/// Each frame kind maps to its trigger: the TS edge events and the
/// close/replace payload tags push now, the progress events push on
/// the interval, everything else stays silent.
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
  // The non-`session_event` frame kinds the pump carries: a side
  // question does not.
  let side_question_payload = serde_json::to_vec(&json!({
      "type": "side_question_event",
      "activeSessionId": "s",
      "event": { "type": "message_end" },
  }))
  .unwrap();
  cases.push((
    "side_question_event".to_string(),
    OutboundFrame::new(
      side_question_payload,
      OutboundType::SideQuestionEvent,
      "s".into(),
    ),
    RosterTrigger::Silent,
  ));
  for kind in ["session_closed", "session_replaced"] {
    let payload = serde_json::to_vec(&json!({ "type": kind, "activeSessionId": "s" })).unwrap();
    cases.push((
      kind.to_string(),
      OutboundFrame::new(payload, OutboundType::SessionEvent, "s".into()),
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

/// Each move of the job table's pulse asks for one flush, and the
/// watcher ends once the table is gone.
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

/// One pending flag bounds the backlog: a burst of requests behind a
/// slow supervisor collapses into a couple of flushes with the latest
/// state — an unbounded queue would drain every request one by one.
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
          // A slow supervisor: the answer lags every request.
          tokio::time::sleep(Duration::from_millis(400)).await;
          sink
            .lock()
            .unwrap()
            .push(request["command"]["summary"].clone());
          let response = serde_json::to_string(&crate::protocol::response_line(
            &crate::protocol::response_success(request["id"].as_str(), "worker_roster_delta", None),
          ))
          .unwrap();
          writer.write_all(response.as_bytes()).await.unwrap();
          writer.write_all(b"\n").await.unwrap();
        }
      });
    }
  });
  let (_session_dir, worker) =
    crate::durable_test_support::created_worker("roster-burst", json!(["answer"])).await;
  let queue = RosterPushQueue::spawn(crate::worker::RosterPushContext {
    core: Arc::clone(&worker.core),
    session: worker.session.clone(),
    user_bash: Arc::clone(&worker.user_bash),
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
  worker.close_hosted_session().await;
}
