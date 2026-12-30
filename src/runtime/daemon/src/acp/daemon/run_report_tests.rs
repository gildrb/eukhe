use super::*;
use crate::durable_test_support::{created_worker, cx, worker_entries};
use eukhe_core::orchestration::directors::{FoundLeft, DIRECTORS_DOC};

async fn worker_report(worker: &crate::worker::Worker) -> anyhow::Result<Value> {
  let response = worker.dispatch("get_state", &json!({})).await;
  assert!(response.success, "{response:?}");
  let summary = serde_json::from_value(response.data.expect("worker state"))?;
  let turn = Turn {
    acp_session_id: "acp",
    daemon_session_id: "worker",
    turn_id: 1,
    reply: &json!({ "result": { "stopReason": "end_turn" } }),
    answer: None,
    before: None,
  };
  Ok(notification(
    &turn,
    Some(&AcceptanceState::default()),
    Some((Vec::new(), Vec::new())),
    Ok(summary),
  ))
}

#[tokio::test]
async fn report_distinguishes_empty_present_and_unreadable_work() -> anyhow::Result<()> {
  let (_dir, worker) = created_worker("worker", json!(["Step one is done."])).await;
  let prompt = worker
    .dispatch("prompt_and_wait", &json!({ "message": "Do both steps" }))
    .await;
  assert!(prompt.success, "{prompt:?}");
  let empty = worker_report(&worker).await?;
  assert_eq!(empty["params"]["left"], json!([]));
  assert!(empty["params"].get("unreadable").is_none());

  let hosted = worker.ready_session()?;
  let main = hosted.main()?;
  let id = main.id();
  let input = worker_entries(&worker)
    .await
    .into_iter()
    .find(eukhe_core::storage::is_input_entry)
    .expect("prompt input");
  main
    .commit(
      move |tx| async move {
        let draft = tx.doc(&DIRECTORS_DOC, id).await?;
        let found = FoundLeft {
          input: None,
          items: vec!["Step two".to_owned()],
          newest_input: Some(input.id),
        };
        draft.set("foundLeft", eukhe_chord::json::to_json(&found)?)?;
        Ok(())
      },
      cx(),
    )
    .await?;
  let present = worker_report(&worker).await?;
  assert_eq!(present["params"]["left"], json!(["Step two"]));
  assert!(present["params"].get("unreadable").is_none());

  hosted.close(cx()).await?;
  let unreadable = worker_report(&worker).await?;
  assert_eq!(unreadable["params"]["left"], json!([]));
  assert_eq!(unreadable["params"]["unreadable"], json!(["left"]));
  Ok(())
}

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
