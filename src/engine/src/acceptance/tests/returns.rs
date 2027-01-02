use super::*;
use crate::acceptance::{checks_at, format_acceptance_status, AnswerChecks};
use crate::orchestration::autonomous::tests::open_jsonl;
use crate::orchestration::autonomous::{open_doc, write_doc};

#[tokio::test]
async fn a_counterexample_overrules_a_survivor_and_returns_evidence_until_the_cap() {
  let setup = setup();
  let (harness, root) = setup.memory().await;
  setup
    .accept(&harness, &root, vec![command("cargo test")], Some(1))
    .await;
  setup.runner.script(vec![exited(0, "ok")]);
  setup
    .attacker
    .script(&[AttackOutcome::Survived, AttackOutcome::Fails]);
  setup
    .faux
    .set_responses(vec![answer("done"), answer("still done")]);

  run(&harness, &root, "square the input").await;

  let report = acceptance_report(&harness, root.id(), 0, cx())
    .await
    .expect("report");
  let got = report.acceptance;
  assert_eq!((got.label, report.exit_code), (AcceptanceLabel::Failed, 1));
  assert_eq!(
    got.last_end.as_ref().map(|end| (end.label, end.returns)),
    Some((AcceptanceLabel::Failed, 1))
  );
  assert_eq!(
    acceptance_report(&harness, root.id(), 17, cx())
      .await
      .expect("report")
      .exit_code,
    17
  );
  assert_eq!(got.checks.len(), 1);
  assert_eq!(
    got.checks[0]
      .result_at(got.state)
      .map(|result| result.verdict),
    Some(CheckVerdict::Confirmed)
  );
  assert_eq!(setup.runner.commands(), ["cargo test"]);
  assert_eq!(setup.attacker.probes().len(), 2);
  let entries = entries(&root).await;
  let texts = user_texts(&entries);
  let evidence = "`./answer 7` gives 0, the task requires 49";
  assert_eq!(texts.len(), 2);
  assert!(texts[1].contains(evidence), "{}", texts[1]);
  assert!(texts[1].contains("return 1 of 1"));
  let rows = verdict_rows(&entries);
  assert_eq!(rows.len(), 2);
  assert_eq!(rows[0].2["outcome"], "returned");
  assert_eq!(rows[1].2["outcome"], "failed");
  for (text, _, details) in rows {
    assert!(text.contains(evidence), "{text}");
    assert_eq!(details["checks"], json!(got.checks));
    assert_eq!(details["attacks"], json!(got.attacks));
  }
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn a_counterexample_stops_probing_until_the_worker_changes_the_state() {
  let setup = setup();
  let (harness, root) = setup.memory().await;
  setup
    .accept(&harness, &root, vec![command("cargo test")], Some(1))
    .await;
  setup.runner.script(vec![exited(0, "ok"), exited(0, "ok")]);
  setup.attacker.script(&[
    AttackOutcome::Fails,
    AttackOutcome::Clean,
    AttackOutcome::Clean,
  ]);
  setup
    .faux
    .set_responses(vec![answer("done"), call("work", "fix"), answer("fixed")]);

  run(&harness, &root, "square the input").await;

  let got = state(&harness, &root).await;
  assert_eq!(got.label, AcceptanceLabel::ChecksPassedUnconfined);
  assert_eq!(got.last_end.as_ref().map(|end| end.returns), Some(1));
  let probes = setup.attacker.probes();
  assert_eq!(probes.len(), 3);
  assert_ne!(probes[0].at, got.state);
  assert_eq!((probes[1].at, probes[2].at), (got.state, got.state));
  assert_eq!(
    got.attacks,
    [
      attacked(AttackOutcome::Clean, got.state, 1),
      attacked(AttackOutcome::Clean, got.state, 2)
    ]
  );
  let rows = verdict_rows(&entries(&root).await);
  assert_eq!(rows.len(), 2);
  assert!(rows[0].0.contains("the task requires 49"));
  assert!(!rows[1].0.contains("the task requires 49"));
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn reopening_a_judge_only_pass_keeps_the_attacks_but_not_the_certificate() {
  let dir = tempfile::tempdir().expect("tempdir");
  let setup = setup();
  let (harness, root) = setup.open(open_jsonl(dir.path()).await).await;
  setup
    .accept(&harness, &root, vec![CheckSpec::intent()], None)
    .await;
  setup
    .judge
    .replies
    .lock()
    .expect("replies")
    .push_back(JudgeReply::Text("PASS\nhello.txt exists".to_owned()));
  setup.attacker.script(&[AttackOutcome::Clean; 2]);
  setup
    .faux
    .set_responses(vec![call("work", "w1"), answer("hello.txt written")]);
  run(&harness, &root, "write hello.txt").await;
  let id = root.id();
  let task_id = root
    .commit(
      move |tx| async move {
        let (draft, mut doc) = open_doc(&tx, &ACCEPTANCE_DOC, id).await?;
        doc.last_end.as_mut().expect("end").label = AcceptanceLabel::ChecksPassedUnconfined;
        write_doc(&draft, &doc)?;
        Ok(doc.yield_record.expect("yield").task_id)
      },
      cx(),
    )
    .await
    .expect("store the old verdict");
  harness.close(cx()).await.expect("close");
  setup.cell.clear();

  let (harness, root) = setup.open(open_jsonl(dir.path()).await).await;
  let report = acceptance_report(&harness, root.id(), 0, cx())
    .await
    .expect("report");
  let got = report.acceptance;
  let label = AcceptanceLabel::ChecksPassedNotCertified;
  assert_eq!((got.label, report.exit_code), (label, 3));
  assert_eq!(got.last_end.map(|end| end.label), Some(label));
  assert_eq!(
    got.attacks,
    [
      attacked(AttackOutcome::Clean, got.state, 1),
      attacked(AttackOutcome::Clean, got.state, 2)
    ]
  );
  assert_eq!(
    checks_at(&harness, root.id(), task_id, cx())
      .await
      .expect("checks"),
    AnswerChecks::Ended(label)
  );
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn a_legacy_uncertified_end_cannot_replay_as_a_pass_after_restart() {
  let dir = tempfile::tempdir().expect("tempdir");
  let setup = setup();
  let (harness, root) = setup.open(open_jsonl(dir.path()).await).await;
  setup
    .accept(&harness, &root, vec![command("cargo test")], Some(2))
    .await;
  setup.runner.script(vec![exited(0, "ok")]);
  setup.attacker.script(&[AttackOutcome::Survived]);
  setup.faux.set_responses(vec![answer("done")]);
  run(&harness, &root, "square the input").await;

  let id = root.id();
  let task_id = root
    .commit(
      move |tx| async move {
        let (draft, mut doc) = open_doc(&tx, &ACCEPTANCE_DOC, id).await?;
        doc.attacks[0].outcome = AttackOutcome::Fails;
        doc.last_end.as_mut().expect("the old end").returns = 1;
        write_doc(&draft, &doc)?;
        Ok(doc.yield_record.expect("the old yield").task_id)
      },
      cx(),
    )
    .await
    .expect("store the old verdict");
  harness.close(cx()).await.expect("close");
  setup.cell.clear();

  let (harness, root) = setup.open(open_jsonl(dir.path()).await).await;
  let got = state(&harness, &root).await;
  assert_eq!(
    (got.label, got.tries, got.last_end),
    (AcceptanceLabel::Failed, 1, None)
  );
  assert_eq!(
    checks_at(&harness, root.id(), task_id, cx())
      .await
      .expect("checks"),
    AnswerChecks::Returned
  );
  std::fs::write(setup.cwd().join("answer"), "fixed").expect("write");
  let stale = state(&harness, &root).await;
  assert_eq!((stale.label, stale.tries), (AcceptanceLabel::Unverified, 0));
  assert!(stale.counterexample().is_none());
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn a_refuted_claim_returns_its_evidence_then_ends_failed() {
  let setup = setup();
  let (harness, root) = setup.memory().await;
  setup
    .accept(&harness, &root, vec![command("cargo test")], Some(2))
    .await;
  setup.runner.script(vec![exited(1, "2 tests failed")]);
  setup.faux.set_responses(vec![
    answer("done"),
    answer("it is done, really"),
    answer("nothing to fix"),
  ]);

  run(&harness, &root, "do it").await;

  let entries = entries(&root).await;
  let texts = user_texts(&entries);
  assert_eq!(texts.len(), 3, "{texts:?}");
  assert_eq!(
        texts[1],
        "[acceptance: not verified] The harness checked your claim that the task is done: an acceptance check failed or could not judge the current state (return 1 of 2).\n\n1. command `cargo test` (expect exit 0): refuted: exited with code 1\n\n<evidence>\n2 tests failed\n</evidence>\n\nFix the work so that every check passes (a check that could not judge, e.g. a timeout, runs again too), then finish again. Every check runs again on the final state; only the task's owner sets checks."
    );
  assert!(texts[2].contains("(return 2 of 2)"), "{}", texts[2]);
  assert_eq!(
    user_origins(&entries),
    vec![
      InputOrigin::User,
      InputOrigin::Director,
      InputOrigin::Director
    ]
  );
  let rows: Vec<String> = verdict_rows(&entries)
    .into_iter()
    .map(|(text, _, _)| text)
    .collect();
  assert_eq!(
        rows,
        vec![
            "Acceptance not verified: check 1 refuted (exited with code 1). Returned to the worker (1 of 2).".to_owned(),
            "Acceptance not verified: check 1 refuted (exited with code 1). Returned to the worker (2 of 2).".to_owned(),
            "Acceptance failed: check 1 refuted (exited with code 1).".to_owned(),
        ]
    );
  let got = state(&harness, &root).await;
  assert_eq!(
    (
      got.label,
      got.claimed,
      got.tries,
      got.last_end.map(|end| end.label)
    ),
    (
      AcceptanceLabel::Failed,
      false,
      0,
      Some(AcceptanceLabel::Failed)
    )
  );
  assert_eq!(setup.runner.commands(), vec!["cargo test".to_owned()]);
  assert_eq!(
    acceptance_report(&harness, root.id(), 0, cx())
      .await
      .expect("report")
      .exit_code,
    1
  );
  setup.runner.script(vec![exited(1, "2 tests failed")]);
  setup.faux.set_responses(vec![
    answer("you are welcome"),
    answer("still nothing to fix"),
    answer("still nothing to fix"),
  ]);
  run(&harness, &root, "thanks anyway").await;
  let texts = user_texts(&self::entries(&root).await);
  assert_eq!(texts[3], "thanks anyway");
  assert_eq!(state(&harness, &root).await.label, AcceptanceLabel::Failed);
  assert_eq!(
    setup.runner.commands(),
    vec!["cargo test".to_owned(), "cargo test".to_owned()]
  );
  harness.close(cx()).await.expect("close");
}

#[tokio::test]
async fn the_closing_line_counts_the_returns_a_failed_claim_made() {
  let setup = setup();
  let (harness, root) = setup.memory().await;
  setup
    .accept(&harness, &root, vec![command("cargo test")], None)
    .await;
  setup.runner.script(vec![exited(1, "2 tests failed")]);
  setup.faux.set_responses(vec![
    answer("done"),
    answer("done"),
    answer("done"),
    answer("done"),
  ]);

  run(&harness, &root, "do it").await;

  let got = state(&harness, &root).await;
  assert_eq!(
    (
      got.tries,
      got.last_end.as_ref().map(|end| (end.label, end.returns))
    ),
    (0, Some((AcceptanceLabel::Failed, 3)))
  );
  let status = format_acceptance_status(&got).expect("the status");
  assert_eq!(
    status.lines().next(),
    Some("Acceptance: failed (revision 1, returns 3 of 3).")
  );
  harness.close(cx()).await.expect("close");
}
