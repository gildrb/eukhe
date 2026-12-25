use super::*;

/// The wire shape clients read: the state flattened, the verdict a
/// number, absent fields omitted.
#[test]
fn a_status_round_trips_in_its_wire_shape() {
  let status = LoopStatus {
    state: LoopState {
      phase: LoopPhase::Ended {
        end: LoopEnd::Satisfied,
      },
      iteration: 3,
      remaining: Some(7),
      deadline_ms: None,
      condition: Some(LoopCondition {
        command: "test -f done".to_owned(),
        until: true,
        stated: false,
      }),
      prompt: "fix it".to_owned(),
      failures: 0,
      last_check: Some(LoopCheck {
        iteration: 3,
        evidence: LoopEvidence::Exited { code: 0 },
      }),
    },
    limit: Some(LoopLimit::Iterations { iterations: 10 }),
    started_at_ms: Some(5),
    verdict: Some(LoopVerdict::Confirmed),
    message: None,
  };
  let text = serde_json::to_string(&status).expect("encode");
  assert_eq!(
    text,
    r#"{"phase":{"state":"ended","end":"satisfied"},"iteration":3,"remaining":7,"condition":{"command":"test -f done","until":true},"prompt":"fix it","failures":0,"lastCheck":{"iteration":3,"evidence":{"kind":"exited","code":0}},"limit":{"kind":"iterations","iterations":10},"startedAtMs":5,"verdict":0}"#
  );
  assert_eq!(
    serde_json::from_str::<LoopStatus>(&text).expect("decode"),
    status
  );
}

/// A stated condition and a judge's ruling in their wire shape; a
/// condition stored before stated conditions existed reads as a
/// command.
#[test]
fn a_stated_condition_and_a_ruling_round_trip() {
  let check = LoopCheck {
    iteration: 2,
    evidence: LoopEvidence::Ruled { met: false },
  };
  let condition = LoopCondition {
    command: "the tests pass".to_owned(),
    until: true,
    stated: true,
  };
  let text = serde_json::to_string(&(&condition, check)).expect("encode");
  assert_eq!(
    text,
    r#"[{"command":"the tests pass","until":true,"stated":true},{"iteration":2,"evidence":{"kind":"ruled","met":false}}]"#
  );
  assert_eq!(
    serde_json::to_string(&LoopEvidence::Unruled).expect("encode"),
    r#"{"kind":"unruled"}"#
  );
  let old: LoopCondition =
    serde_json::from_str(r#"{"command":"test -f done","until":false}"#).expect("decode");
  assert!(!old.stated);
}
