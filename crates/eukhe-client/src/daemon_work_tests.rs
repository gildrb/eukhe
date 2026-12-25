use serde_json::json;

use super::*;

/// An idle row as a 0.10.78 supervisor lists it, and the recovering
/// row it lists for a worker that does not answer.
fn idle(name: &str) -> Value {
  json!({
      "id": "711a6f152319", "lifecycle": "live", "activity": "idle",
      "isSessionActive": false, "sessionName": name, "isStreaming": false,
      "isCompacting": false, "isQuotaParked": false, "isBashRunning": false,
      "isRunningTools": false, "hasRunningSubagents": false,
      "attachedClients": 0, "messageCount": 4,
  })
}

#[test]
fn idle_and_recovering_rows_hold_no_work() {
  let recovering = json!({
      "id": "21e8a8e407b4", "lifecycle": "recovering", "activity": "idle",
      "isSessionActive": false, "sessionId": "", "cwd": "",
      "isStreaming": false, "isCompacting": false, "attachedClients": 0,
  });
  assert_eq!(work_in(&[idle("docs"), recovering]), Vec::<String>::new());
}

#[test]
fn each_kind_of_work_is_named_with_its_session() {
  let with = |key: &str, value: Value| {
    let mut row = idle("fix tests");
    row[key] = value;
    row
  };
  let mut untitled = with("isStreaming", json!(true));
  untitled.as_object_mut().expect("row").remove("sessionName");
  untitled["firstMessage"] =
    json!("refactor the launcher so that it waits for work to settle\nmore");
  assert_eq!(
    work_in(&[
      with("isStreaming", json!(true)),
      with("activity", json!("working")),
      with("isCompacting", json!(true)),
      with("isBashRunning", json!(true)),
      with("isQuotaParked", json!(true)),
      with("retry", json!({"attempt": 1})),
      with("hasRunningSubagents", json!(true)),
      with("waitingOn", json!({"jobs": 1})),
      with("waitingOn", Value::Null),
      untitled,
    ]),
    [
      "a turn in \"fix tests\"",
      "a turn in \"fix tests\"",
      "a compaction in \"fix tests\"",
      "a shell command in \"fix tests\"",
      "a turn waiting out a usage limit in \"fix tests\"",
      "a turn retrying its provider in \"fix tests\"",
      "running subagents in \"fix tests\"",
      "background work in \"fix tests\"",
      "a turn in \"refactor the launcher so that it waits f...\"",
    ]
  );
}

#[test]
fn a_phrase_names_three_sessions_then_counts() {
  let work = |count: usize| {
    (0..count)
      .map(|at| format!("a turn in \"s{at}\""))
      .collect::<Vec<_>>()
  };
  assert_eq!(
    [1, 2, 3, 5].map(|count| describe(&work(count))),
    [
      "a turn in \"s0\"",
      "a turn in \"s0\" and a turn in \"s1\"",
      "a turn in \"s0\", a turn in \"s1\" and a turn in \"s2\"",
      "a turn in \"s0\", a turn in \"s1\", a turn in \"s2\", and 2 more",
    ]
  );
}
