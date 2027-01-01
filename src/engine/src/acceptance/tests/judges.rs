use super::*;
use crate::acceptance::watch_acceptance_updates;
use crate::orchestration::autonomous::tests::open_jsonl;

pub(super) fn judge_requests(setup: &Setup) -> Vec<JudgeRequest> {
  setup.judge.requests.lock().expect("requests").clone()
}

fn intent_messages(request: &JudgeRequest) -> Vec<String> {
  match &request.question {
    JudgeQuestion::Intent(messages) => messages.clone(),
    JudgeQuestion::Condition(condition) | JudgeQuestion::Stated(condition) => {
      panic!("a condition, not the intent: {condition}")
    }
    JudgeQuestion::Report | JudgeQuestion::WorkLeft => {
      panic!("a final answer, not the intent")
    }
    JudgeQuestion::Attack(_) | JudgeQuestion::Witness { .. } => {
      panic!("a blind attack, not the intent")
    }
  }
}

#[tokio::test]
async fn the_condition_request_keeps_a_failed_observation_after_noisy_output() {
  let setup = setup();
  let (harness, root) = setup.memory().await;
  let condition = "the build and tests pass";
  setup
    .accept(
      &harness,
      &root,
      vec![CheckSpec::Judge {
        condition: condition.to_owned(),
        evidence: vec!["build".to_owned(), "test".to_owned()],
        model: None,
      }],
      Some(0),
    )
    .await;
  setup.runner.script(vec![
    exited(0, &"界".repeat(60_000)),
    exited(1, "missing file ❌"),
  ]);
  setup
    .judge
    .replies
    .lock()
    .expect("replies")
    .push_back(JudgeReply::Text("FAIL\ntests failed".to_owned()));
  setup.faux.set_responses(vec![answer("done")]);

  run(&harness, &root, "build and test").await;

  let requests = judge_requests(&setup);
  assert_eq!(requests.len(), 1);
  let request = &requests[0];
  assert_eq!(
    request.question,
    JudgeQuestion::Condition(condition.to_owned())
  );
  let evidence = &request.evidence;
  assert!(evidence.starts_with("`build`: exited with code 0\n界"));
  assert!(evidence.ends_with("[truncated]\n\n`test`: exited with code 1\nmissing file ❌"));
  assert_eq!(evidence.chars().count(), 60_000);
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn the_intent_judge_reads_the_users_messages_and_never_the_workers() {
  let setup = setup();
  let (harness, root) = setup.memory().await;
  std::fs::write(
    setup.cwd().join("flags.txt"),
    "--verbose prints every step\n",
  )
  .expect("write");
  setup
    .accept(
      &harness,
      &root,
      vec![command("cargo test"), CheckSpec::intent()],
      None,
    )
    .await;
  setup.runner.script(vec![exited(0, "3 passed")]);
  setup
    .judge
    .replies
    .lock()
    .expect("replies")
    .push_back(JudgeReply::Text(
      "PASS\n1. a --verbose flag: flags.txt".to_owned(),
    ));
  setup.faux.set_responses(vec![
    call("work", "w1"),
    answer("WORKER-SUMMARY: I added the flag and everything is perfect"),
  ]);

  run(&harness, &root, "add a --verbose flag").await;

  let requests = judge_requests(&setup);
  assert_eq!(requests.len(), 1);
  let request = &requests[0];
  assert_eq!(
    intent_messages(request),
    vec!["add a --verbose flag".to_owned()]
  );
  assert!(
    request
      .evidence
      .contains("Acceptance check 1 ran `cargo test`: exited with code 0\n3 passed"),
    "{}",
    request.evidence
  );
  assert!(
    request
      .evidence
      .contains("--- flags.txt\n--verbose prints every step"),
    "{}",
    request.evidence
  );
  let prompt = judge_prompt(request);
  assert!(
    prompt.contains(
      "<user_messages>\n<message n=\"1\">\nadd a --verbose flag\n</message>\n</user_messages>"
    ),
    "{prompt}"
  );
  assert!(!prompt.contains("WORKER-SUMMARY"), "{prompt}");
  let got = state(&harness, &root).await;
  assert_eq!(got.label, AcceptanceLabel::ChecksPassedUnconfined);
  assert_eq!(
    got.checks[1].result.as_ref().map(|result| result.verdict),
    Some(CheckVerdict::Confirmed)
  );
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn a_requirement_added_later_extends_the_task() {
  let setup = setup();
  let (harness, root) = setup.memory().await;
  setup
    .accept(&harness, &root, vec![CheckSpec::intent()], None)
    .await;
  {
    let mut replies = setup.judge.replies.lock().expect("replies");
    replies.push_back(JudgeReply::Text("PASS\nhello.txt exists".to_owned()));
    replies.push_back(JudgeReply::Text("FAIL\nbye.txt is missing".to_owned()));
    replies.push_back(JudgeReply::Text("PASS\nboth files exist".to_owned()));
  }
  setup
    .faux
    .set_responses(vec![call("work", "w1"), answer("hello.txt written")]);
  run(&harness, &root, "write hello.txt").await;
  let first = state(&harness, &root).await;
  assert_eq!(first.label, AcceptanceLabel::ChecksPassedNotCertified);

  setup.faux.set_responses(vec![
    answer("sure, done"),
    call("work", "w2"),
    answer("bye.txt written"),
  ]);
  run(&harness, &root, "also write bye.txt").await;

  let requests = judge_requests(&setup);
  assert_eq!(requests.len(), 3);
  let both = vec![
    "write hello.txt".to_owned(),
    "also write bye.txt".to_owned(),
  ];
  assert_eq!(
    intent_messages(&requests[0]),
    vec!["write hello.txt".to_owned()]
  );
  assert_eq!(intent_messages(&requests[1]), both);
  assert_eq!(intent_messages(&requests[2]), both);
  let outcomes: Vec<Value> = verdict_rows(&entries(&root).await)
    .into_iter()
    .map(|(_, _, details)| details["outcome"].clone())
    .collect();
  assert_eq!(
    outcomes,
    vec![
      json!("checks_passed_not_certified"),
      json!("returned"),
      json!("checks_passed_not_certified")
    ]
  );
  let last = state(&harness, &root).await;
  assert_eq!(last.label, AcceptanceLabel::ChecksPassedNotCertified);
  assert_ne!(last.state, first.state);
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn the_intent_check_alone_ends_done_not_certified() {
  let setup = setup();
  let (harness, root) = setup.memory().await;
  setup
    .accept(&harness, &root, vec![CheckSpec::intent()], None)
    .await;
  setup
    .judge
    .replies
    .lock()
    .expect("replies")
    .push_back(JudgeReply::Text("PASS\nhello.txt exists".to_owned()));
  setup
    .faux
    .set_responses(vec![call("work", "w1"), answer("hello.txt written")]);
  run(&harness, &root, "write hello.txt").await;

  let got = state(&harness, &root).await;
  assert_eq!(got.label, AcceptanceLabel::ChecksPassedNotCertified);
  assert_eq!(
    uncertified_line(&got),
    "done; not certified: only the intent check ran"
  );
  let rows = verdict_rows(&entries(&root).await);
  assert_eq!(
        rows.last().map(|(text, _, _)| text.as_str()),
        Some(
            "Acceptance checks passed, not certified: 1 acceptance check confirmed; only the intent check ran."
        )
    );

  let with = |spec: CheckSpec| {
    let mut checks = got.checks.clone();
    checks.insert(
      0,
      AcceptanceCheck {
        spec,
        protected: Vec::new(),
        result: None,
        strength: None,
      },
    );
    AcceptanceState {
      checks,
      ..got.clone()
    }
  };
  assert_eq!(
    uncertified_line(&with(CheckSpec::Judge {
      condition: "the README names the flag".to_owned(),
      evidence: Vec::new(),
      model: None,
    })),
    "done; not certified: only judges ran"
  );
  assert_eq!(
    uncertified_line(&with(CheckSpec::Command {
      command: "true".to_owned(),
      expect: 0,
      timeout_ms: None,
      protect: Vec::new(),
      strength: None,
    })),
    "done; not certified: the checks were not shown to catch broken code"
  );
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn a_side_question_neither_ends_nor_fails_the_task() {
  let setup = setup();
  let (harness, root) = setup.memory().await;
  setup
    .accept(&harness, &root, vec![CheckSpec::intent()], None)
    .await;
  {
    let mut replies = setup.judge.replies.lock().expect("replies");
    replies.push_back(JudgeReply::Text("PASS\nthe parser exists".to_owned()));
    replies.push_back(JudgeReply::Text(
      "PASS\nThe second message is a side question; the parser still exists.".to_owned(),
    ));
  }
  setup
    .faux
    .set_responses(vec![call("work", "w1"), answer("parser written")]);
  run(&harness, &root, "write the parser").await;
  assert_eq!(
    state(&harness, &root).await.label,
    AcceptanceLabel::ChecksPassedNotCertified
  );

  setup
    .faux
    .set_responses(vec![answer("It reads one token at a time.")]);
  run(&harness, &root, "how does the parser read its input?").await;

  let entries = entries(&root).await;
  assert_eq!(
    user_origins(&entries),
    vec![InputOrigin::User, InputOrigin::User],
    "nothing went back to the worker"
  );
  assert_eq!(
    intent_messages(&judge_requests(&setup)[1]),
    vec![
      "write the parser".to_owned(),
      "how does the parser read its input?".to_owned()
    ]
  );
  let got = state(&harness, &root).await;
  assert_eq!(
    (got.label, got.tries, got.last_end.map(|end| end.label)),
    (
      AcceptanceLabel::ChecksPassedNotCertified,
      0,
      Some(AcceptanceLabel::ChecksPassedNotCertified)
    )
  );
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn an_edit_outside_the_session_makes_the_verdict_stale() {
  let setup = setup();
  let (harness, root) = setup.memory().await;
  setup
    .accept(&harness, &root, vec![command("cargo test")], None)
    .await;
  setup.runner.script(vec![exited(0, "ok"), exited(0, "ok")]);
  setup.faux.set_responses(vec![answer("done")]);
  run(&harness, &root, "do it").await;
  let verified = state(&harness, &root).await;
  assert_eq!(verified.label, AcceptanceLabel::ChecksPassedUnconfined);
  assert_eq!(state(&harness, &root).await.state, verified.state);

  std::fs::write(setup.cwd().join("notes.md"), "edited outside").expect("write");

  let stale = state(&harness, &root).await;
  assert_ne!(stale.state, verified.state);
  assert_eq!(stale.label, AcceptanceLabel::Unverified);
  assert_eq!(
    acceptance_report(&harness, root.id(), 0, cx())
      .await
      .expect("report")
      .exit_code,
    1
  );

  setup.faux.set_responses(vec![answer("checked again")]);
  run(&harness, &root, "is it still done?").await;
  assert_eq!(
    state(&harness, &root).await.label,
    AcceptanceLabel::ChecksPassedUnconfined
  );
  assert_eq!(
    setup.runner.commands(),
    vec!["cargo test".to_owned(), "cargo test".to_owned()]
  );
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn a_later_effect_of_the_worker_makes_the_result_unverified_again() {
  let setup = setup();
  let (harness, root) = setup.memory().await;
  setup
    .accept(&harness, &root, vec![command("cargo test")], None)
    .await;
  setup.runner.script(vec![exited(0, "ok")]);
  setup.faux.set_responses(vec![answer("done")]);
  run(&harness, &root, "do it").await;
  assert_eq!(
    state(&harness, &root).await.label,
    AcceptanceLabel::ChecksPassedUnconfined
  );

  setup
    .runner
    .script(vec![exited(1, "1 failed"), exited(1, "1 failed")]);
  let mut updates = watch_acceptance_updates(&harness, root.id(), cx()).expect("watch");
  assert_eq!(
    updates.next().await.map(|state| state.label),
    Some(AcceptanceLabel::ChecksPassedUnconfined)
  );
  setup.faux.set_responses(vec![
    call("work", "w1"),
    answer("changed it"),
    answer("cannot fix"),
    answer("cannot fix"),
    answer("cannot fix"),
  ]);
  run(&harness, &root, "one more thing").await;

  let stale = updates.next().await.expect("the effect is heard");
  assert_eq!(
    (
      stale.label,
      stale.last_end.clone(),
      stale.checks[0].result.is_some()
    ),
    (AcceptanceLabel::Unverified, None, true)
  );
  let mut last = stale;
  while last.last_end.is_none() {
    last = updates.next().await.expect("the verdict is heard");
  }
  assert_eq!(last.label, AcceptanceLabel::Failed);
  assert_eq!(state(&harness, &root).await.label, AcceptanceLabel::Failed);
  assert_eq!(
    setup.runner.commands(),
    vec!["cargo test".to_owned(), "cargo test".to_owned()]
  );
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn the_verdict_its_checks_and_evidence_are_recorded_and_watched() {
  let dir = tempfile::tempdir().expect("tempdir");
  let setup = setup();
  let (harness, root) = setup.open(open_jsonl(dir.path()).await).await;
  let mut updates = watch_acceptance_updates(&harness, root.id(), cx()).expect("watch");
  assert_eq!(updates.next().await, Some(AcceptanceState::default()));
  let set = setup
    .accept(&harness, &root, vec![command("cargo test")], None)
    .await;
  assert_eq!(updates.next().await, Some(set));
  setup.runner.script(vec![exited(0, "3 passed")]);
  setup.faux.set_responses(vec![answer("done")]);

  run(&harness, &root, "do it").await;

  let mut heard = Vec::new();
  loop {
    let update = updates.next().await.expect("an update");
    let ended = update.last_end.is_some();
    heard.push((update.label, update.claimed));
    if ended {
      break;
    }
  }
  assert_eq!(
    heard.last(),
    Some(&(AcceptanceLabel::ChecksPassedUnconfined, false)),
    "{heard:?}"
  );
  let verified = timeless(state(&harness, &root).await);
  let rows = verdict_rows(&entries(&root).await);
  assert_eq!(rows.len(), 1);
  let mut recorded = rows[0].2["checks"].clone();
  recorded[0]["result"]["judgedAt"] = json!(0);
  recorded[0]["strength"]["measuredAt"] = json!(0);
  assert_eq!(
    recorded,
    serde_json::to_value(&verified.checks).expect("encode")
  );
  assert_eq!(recorded[0]["result"]["evidence"], "3 passed");
  harness.close(cx()).await.expect("close");
  setup.cell.clear();

  let (harness, root) = setup.open(open_jsonl(dir.path()).await).await;
  assert_eq!(timeless(state(&harness, &root).await), verified);
  harness.close(cx()).await.expect("close");
}

async fn start(root: &Conversation, text: &str) {
  root
    .submit(
      InputSubmissionDraft {
        request_id: Some("work".to_owned()),
        content: UserContent::Text(text.to_owned()),
        when_busy: None,
        origin: InputOrigin::User,
        entry: None,
      },
      cx(),
    )
    .await
    .expect("admitted");
}

#[tokio::test]
async fn a_crash_before_a_verdict_is_recorded_runs_the_check_again() {
  let dir = tempfile::tempdir().expect("tempdir");
  let setup = setup();
  let (harness, root) = setup.open(open_jsonl(dir.path()).await).await;
  setup
    .accept(&harness, &root, vec![command("cargo test")], None)
    .await;
  setup.runner.script_then_hang(Vec::new());
  setup.faux.set_responses(vec![answer("done")]);
  start(&root, "do it").await;
  setup.runner.hung().await;
  let waiting = state(&harness, &root).await;
  assert_eq!(
    (
      waiting.label,
      waiting.claimed,
      waiting.checks[0].result.clone()
    ),
    (AcceptanceLabel::Unverified, true, None)
  );
  harness.close(cx()).await.expect("close");
  setup.cell.clear();

  let (harness, root) = setup.open(open_jsonl(dir.path()).await).await;
  let reopened = state(&harness, &root).await;
  assert_eq!(
    (
      reopened.label,
      reopened.claimed,
      reopened.checks[0].result.clone(),
      reopened.last_end.clone()
    ),
    (AcceptanceLabel::Unverified, true, None, None),
    "a restart invents no verdict"
  );
  assert_eq!(
    acceptance_report(&harness, root.id(), 0, cx())
      .await
      .expect("report")
      .exit_code,
    1
  );
  setup.runner.script(vec![exited(0, "ok")]);
  setup.faux.set_responses(vec![answer("done")]);
  harness.resume().expect("resume");
  harness.wait_for_idle(cx()).await.expect("idle");

  let got = state(&harness, &root).await;
  assert_eq!(
    (got.label, got.claimed, got.last_end.map(|end| end.label)),
    (
      AcceptanceLabel::ChecksPassedUnconfined,
      false,
      Some(AcceptanceLabel::ChecksPassedUnconfined)
    )
  );
  assert_eq!(setup.runner.commands(), vec!["cargo test", "cargo test"]);
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn a_crash_during_an_attack_spends_the_attempt_without_inventing_a_result() {
  let dir = tempfile::tempdir().expect("tempdir");
  let setup = setup();
  let (harness, root) = setup.open(open_jsonl(dir.path()).await).await;
  setup
    .accept(&harness, &root, vec![command("true")], Some(0))
    .await;
  setup.runner.script(vec![exited(0, ""), exited(0, "")]);
  setup.breaker.always(Measurement {
    planned: 2,
    ..measured(1, 1, &[])
  });
  let (started, launched) = tokio::sync::oneshot::channel();
  *setup.attacker.hang_next.lock().expect("attacker") = Some(started);
  setup.faux.set_responses(vec![answer("done")]);
  start(&root, "square the input").await;
  tokio::select! {
    result = launched => result.expect("the first attack started"),
    result = harness.wait_for_idle(cx()) => panic!("no probe before idle: {result:?}"),
  }
  harness.close(cx()).await.expect("close");
  setup.cell.clear();

  let (harness, root) = setup.open(open_jsonl(dir.path()).await).await;
  let reopened = state(&harness, &root).await;
  assert!(reopened.claimed && reopened.last_end.is_none());
  assert_eq!(reopened.attacks.len(), 1);
  assert_eq!(reopened.attacks[0].outcome, AttackOutcome::Unrun);
  std::fs::write(setup.cwd().join("answer"), "changed").expect("change workspace");
  setup
    .attacker
    .script(&[AttackOutcome::Clean, AttackOutcome::Fails]);
  setup.faux.set_responses(vec![answer("done")]);
  harness.resume().expect("resume");
  harness.wait_for_idle(cx()).await.expect("idle");

  let got = state(&harness, &root).await;
  assert_ne!(got.state, reopened.state);
  assert_eq!(got.label, AcceptanceLabel::ChecksPassedNotCertified);
  assert_eq!(setup.attacker.probes().len(), 2);
  assert_eq!(got.attacks.len(), 2);
  assert_eq!(got.attacks[0], reopened.attacks[0]);
  assert_eq!(got.attacks[1], attacked(AttackOutcome::Clean, got.state, 2));
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn a_reopened_session_keeps_its_verdicts_and_judges_a_waiting_claim_again() {
  let dir = tempfile::tempdir().expect("tempdir");
  let setup = setup();
  let (harness, root) = setup.open(open_jsonl(dir.path()).await).await;
  setup
    .accept(
      &harness,
      &root,
      vec![command("cargo test"), command("cargo clippy")],
      Some(0),
    )
    .await;
  setup.runner.script_then_hang(vec![exited(0, "ok")]);
  setup.faux.set_responses(vec![answer("done")]);
  start(&root, "do it").await;
  setup.runner.hung().await;
  harness.close(cx()).await.expect("close");
  setup.cell.clear();

  let (harness, root) = setup.open(open_jsonl(dir.path()).await).await;
  let reopened = state(&harness, &root).await;
  assert_eq!(
    (
      reopened.label,
      reopened.claimed,
      reopened
        .checks
        .iter()
        .map(|check| check.result.as_ref().map(|result| result.verdict))
        .collect::<Vec<_>>(),
    ),
    (
      AcceptanceLabel::Unverified,
      true,
      vec![Some(CheckVerdict::Confirmed), None],
    )
  );
  setup.runner.script(vec![exited(1, "1 warning")]);
  setup.faux.set_responses(vec![answer("done")]);
  harness.resume().expect("resume");
  harness.wait_for_idle(cx()).await.expect("idle");

  let got = state(&harness, &root).await;
  assert_eq!(
    (
      got.label,
      got.claimed,
      got
        .checks
        .iter()
        .map(|check| check.result.as_ref().map(|result| result.verdict))
        .collect::<Vec<_>>(),
      got.last_end.map(|end| end.label),
    ),
    (
      AcceptanceLabel::Failed,
      false,
      vec![Some(CheckVerdict::Confirmed), Some(CheckVerdict::Refuted)],
      Some(AcceptanceLabel::Failed),
    )
  );
  assert_eq!(
    setup.runner.commands(),
    vec!["cargo test", "cargo clippy", "cargo clippy"]
  );
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn a_change_of_the_checks_discards_every_verdict() {
  let setup = setup();
  let (harness, root) = setup.memory().await;
  setup
    .accept(&harness, &root, vec![command("cargo test")], None)
    .await;
  setup.runner.script(vec![exited(0, "ok")]);
  setup.faux.set_responses(vec![answer("done")]);
  run(&harness, &root, "do it").await;
  assert_eq!(
    state(&harness, &root).await.label,
    AcceptanceLabel::ChecksPassedUnconfined
  );

  let changed = setup
    .accept(
      &harness,
      &root,
      vec![command("cargo test"), command("cargo clippy")],
      None,
    )
    .await;

  assert_eq!(
    changed,
    AcceptanceState {
      label: AcceptanceLabel::Unverified,
      state: changed.state,
      revision: 2,
      checks: vec![
        AcceptanceCheck {
          spec: command("cargo test"),
          protected: Vec::new(),
          result: None,
          strength: None,
        },
        AcceptanceCheck {
          spec: command("cargo clippy"),
          protected: Vec::new(),
          result: None,
          strength: None,
        },
      ],
      claimed: false,
      tries: 0,
      max_returns: 3,
      last_end: None,
      attacks: Vec::new(),
    }
  );
  let too_many = set_acceptance(
    &harness,
    root.id(),
    vec![command("true"); 65],
    None,
    setup.cwd(),
    cx(),
  )
  .await
  .expect_err("65 checks are refused");
  assert_eq!(
    too_many.to_string(),
    "the acceptance checks were refused: a task carries at most 64 checks"
  );
  assert_eq!(state(&harness, &root).await.revision, 2);
  harness.close(cx()).await.expect("close");
}
