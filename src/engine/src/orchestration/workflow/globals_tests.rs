use super::*;
use eukhe_types::pi_ai::StreamFailureKind;
use eukhe_types::workflow::{WorkflowRunState, WorkflowSize};

#[test]
fn unlabeled_calls_keep_prompts_out_of_both_rosters_without_changing_replay_keys(
) -> anyhow::Result<()> {
  let prompt = "Private task: inspect the incident";
  for (options, responsibility) in [
    (json!({}), "Reader 7"),
    (json!({"phase": "Triage"}), "Triage"),
    (json!({"scope": ["src/計測.rs"]}), "src/計測.rs"),
    (json!({"label": "Coverage", "phase": "Proofs"}), "Coverage"),
  ] {
    let args = json!({"ordinal": 7, "occurrence": 2, "prompt": prompt, "options": options});
    let call = call_of(&args, "wf.agent")?;
    let row = fresh_row("31", &call);
    assert_eq!(row.key, resume_key(prompt, &options, 2));
    assert!(row.label.contains(responsibility), "{}", row.label);
    assert!(!row.label.contains("Private"));
    assert_eq!(row.child_name.as_deref(), Some("wf31-7"));
    for name in ["wf31-7", "wf31-7r"] {
      let kwargs = spawn_kwargs(name, &call.options, &Spawn::Help);
      assert_eq!(kwargs["name"], name);
      assert_eq!(kwargs["label"], row.label);
    }
  }
  Ok(())
}

#[test]
fn settlement_before_first_observation_never_publishes_running() -> anyhow::Result<()> {
  let mut attempt = Attempt {
    ordinal: 1,
    session_id: None,
  };
  for status in ["done", "error", "cancelled"] {
    let reply = json!({
      "sessionId": status, "settled": true, "status": status, "answer": "answer"
    });
    assert_eq!(attempt.observe(&reply)?, None);
    assert_eq!(attempt.session_id.as_deref(), Some(status));
    match (status, end_of("agent", &reply)?) {
      ("done", ChildEnd::Settled(Ok(answer))) => assert_eq!(answer, "answer"),
      ("error", ChildEnd::Settled(Err(AgentFailure::Ended { .. })))
      | ("cancelled", ChildEnd::Settled(Err(AgentFailure::Cancelled { .. }))) => {}
      _ => anyhow::bail!("wrong outcome for {status}"),
    }
  }
  Ok(())
}

#[test]
fn cancellation_between_observation_and_commit_preserves_terminal_rows() -> anyhow::Result<()> {
  use super::super::meta::WorkflowMeta;
  use WorkflowAgentStatus::{Cached, Cancelled, Done, Failed, Queued, Running};

  let size = WorkflowSize::Small;
  let mut run = RunRecord::start(
    WorkflowMeta {
      name: "race".to_owned(),
      description: String::new(),
      phases: Vec::new(),
    },
    size,
    size.limits(),
    0.0,
    None,
    "1".to_owned(),
  );
  for ordinal in 1..=4 {
    let call = call_of(
      &json!({"ordinal": ordinal, "occurrence": ordinal, "prompt": "work"}),
      "wf.agent",
    )?;
    admit(&mut run, None, fresh_row("1", &call));
  }
  let mut attempt = Attempt {
    ordinal: 1,
    session_id: None,
  };
  for (status, expected) in [("queued", Queued), ("running", Running)] {
    let reply = json!({"status": status, "settled": false, "sessionId": "active"});
    let observed = attempt
      .observe(&reply)?
      .ok_or_else(|| anyhow::anyhow!("missing progress"))?;
    run.update_agent(1, observed, attempt.session_id.clone())?;
    assert_eq!(run.snapshot("1", "parent").agents[0].status, expected);
  }
  run.update_agent(2, Done, None)?.result = Some(json!("answer"));
  run.update_agent(3, Failed, None)?;
  run.update_agent(4, Cached, None)?.result = Some(Value::Null);
  run.finish(WorkflowRunState::Cancelled);
  for ordinal in 1..=4 {
    for late in [Running, Done, Failed] {
      assert!(run
        .update_agent(ordinal, late, Some("late".to_owned()))
        .is_err());
    }
  }
  let snapshot = run.snapshot("1", "parent");
  assert_eq!(
    snapshot.agents[0].child_session_id.as_deref(),
    Some("active")
  );
  assert_eq!(
    snapshot
      .agents
      .iter()
      .map(|row| row.status)
      .collect::<Vec<_>>(),
    [Cancelled, Done, Failed, Cached]
  );
  assert_eq!((snapshot.done, snapshot.failed, run.reusable()), (1, 1, 2));
  Ok(())
}

#[test]
fn every_child_failure_is_failed_or_restartable_never_an_answer() {
  let failures = [
    ChildFailure::Aborted,
    ChildFailure::Acceptance,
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
