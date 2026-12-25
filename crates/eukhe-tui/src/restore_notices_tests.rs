use serde_json::json;

use super::*;

const SESSION: &str = "session-1";

fn notice(stamp: u64) -> AgentMessage {
  serde_json::from_value(json!({
      "role": "custom",
      "customType": "ipython_state_restored",
      "content": "[python-state-restored]",
      "display": true,
      "details": { "restored": true },
      "timestamp": stamp,
  }))
  .expect("a restore notice")
}

fn user(stamp: u64) -> AgentMessage {
  serde_json::from_value(json!({ "role": "user", "content": "go", "timestamp": stamp }))
    .expect("a user message")
}

/// The calls reach the compiled rule: a recorded notice no longer shows
/// for its session, and still shows for another.
#[test]
fn the_record_runs_as_the_compiled_rule() {
  let mut notices = RestoreNotices::default();
  assert!(notices.shows(SESSION, &notice(5)));
  notices.record(SESSION, [&user(1), &notice(5)]);
  assert!(!notices.shows(SESSION, &notice(5)));
  assert!(notices.shows(SESSION, &user(1)));
  assert!(notices.shows("session-2", &notice(5)));
}
