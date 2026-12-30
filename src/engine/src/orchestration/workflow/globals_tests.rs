use super::*;
use eukhe_types::pi_ai::StreamFailureKind;

#[test]
fn every_child_failure_is_failed_or_restartable_never_an_answer() {
  let failures = [
    ChildFailure::Aborted,
    ChildFailure::Handback,
    ChildFailure::Interrupted,
    ChildFailure::WorkerExited,
    ChildFailure::Undelivered,
    ChildFailure::Stalled,
    ChildFailure::Unreachable,
  ]
  .into_iter()
  .chain(
    StreamFailureKind::ALL
      .iter()
      .copied()
      .map(|kind| ChildFailure::Provider { kind }),
  );
  for failure in failures {
    let state = json!({
      "status": "failed",
      "answer": "partial output is not success",
      "error": "failed child",
      "failure": failure,
    });
    assert!(matches!(
      end_of("child", &state).expect("typed failure"),
      ChildEnd::Settled(Err(_)) | ChildEnd::Interrupted(_)
    ));
  }
  for state in [
    json!({}),
    json!({ "status": "done" }),
    json!({ "status": "failed", "error": "failed" }),
    json!({ "status": "cancelled" }),
    json!({ "status": "unknown" }),
  ] {
    assert!(matches!(
      end_of("child", &state).expect("state"),
      ChildEnd::Settled(Err(_))
    ));
  }
  assert!(end_of(
    "child",
    &json!({
      "status": "failed", "failure": { "cause": "invalid" },
    })
  )
  .is_err());
}

#[test]
fn handback_failure_never_restarts_or_promotes_diagnostic_text() {
  for status in ["error", "done"] {
    let state = json!({
      "status": status,
      "answer": "finished",
      "error": "cannot write src.rs",
      "failure": ChildFailure::Handback,
    });
    assert!(matches!(
      end_of("writer", &state).expect("handback result"),
      ChildEnd::Settled(Err(AgentFailure::Reported { error })) if error == "cannot write src.rs"
    ));
  }
}

#[test]
fn schema_null_is_an_answer_but_missing_or_invalid_json_is_not() {
  assert_eq!(
    checked("```json\nnull\n```", &json!({ "type": "null" })).expect("valid null"),
    Value::Null,
  );
  assert!(checked("no JSON", &json!({ "type": "null" })).is_err());
  assert!(checked("```json\nfalse\n```", &json!({ "type": "null" })).is_err());
}
