use super::*;

#[test]
fn the_turn_end_reads_the_reply() {
  assert_eq!(
    [
      turn_end(&json!({ "id": 1, "result": { "stopReason": "cancelled" } })),
      turn_end(
        &json!({ "id": 1, "error": { "code": -32603, "message": "Internal error",
                    "data": { "details": "eukhe turn failed: no_model" } } })
      ),
    ],
    [
      (json!("cancelled"), None),
      (Value::Null, Some("eukhe turn failed: no_model".to_string())),
    ]
  );
}

#[test]
fn report_keeps_only_check_results_for_the_current_state() -> serde_json::Result<()> {
  let state = AcceptanceState {
    state: 5,
    checks: serde_json::from_value(json!([
      {
        "spec": { "kind": "command", "command": "cargo test" },
        "result": {
          "verdict": "confirmed", "at": 4, "summary": "prior state passed",
          "evidence": "", "judgedAt": 10
        }
      },
      {
        "spec": { "kind": "intent" },
        "result": {
          "verdict": "confirmed", "at": 5, "summary": "current state met",
          "evidence": "", "judgedAt": 11
        }
      }
    ]))?,
    ..AcceptanceState::default()
  };
  let rows: Vec<Value> = state
    .checks
    .iter()
    .map(|check| check_row(check, &state))
    .collect();
  assert_eq!(
    rows,
    vec![
      json!({
          "kind": "command", "text": "`cargo test` passes",
          "verdict": null, "summary": null,
      }),
      json!({
          "kind": "intent", "text": "The result meets the task's intent",
          "verdict": "confirmed", "summary": "current state met",
      }),
    ]
  );
  Ok(())
}

#[test]
fn report_keeps_only_the_observations_for_the_checked_state() -> serde_json::Result<()> {
  let previous = json!({"outcome": "fails", "at": 3, "note": "prior answer", "attackedAt": 10});
  let survived = json!({
    "outcome": "survived", "at": 4, "path": "sum.py", "witness": "sum(1,2)",
    "required": "3", "got": "0", "note": "replacement passed", "attackedAt": 11
  });
  let fails = json!({
    "outcome": "fails", "at": 4, "path": "sum.py", "witness": "sum(-1,2)",
    "required": "1", "got": "3", "note": "original failed", "attackedAt": 12
  });
  let state = AcceptanceState {
    state: 4,
    revision: 7,
    attacks: serde_json::from_value(json!([previous, survived, fails]))?,
    ..AcceptanceState::default()
  };
  let mut params = json!({});
  add_evidence(&mut params, &state);
  assert_eq!(
    params,
    json!({"state": 4, "revision": 7, "attacks": [survived, fails]})
  );
  Ok(())
}
