use eukhe_types::daemon::{QueuedItem, SessionActionSnapshot};
use serde_json::json;

use super::*;

fn queued(id: u64, mode: QueuedMode, text: &str) -> QueuedInput {
  QueuedInput {
    id: Some(SubmissionId::from_number(id)),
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
