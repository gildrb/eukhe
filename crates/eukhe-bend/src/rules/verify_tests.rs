use super::*;

fn confirmed(at: u64) -> Slot {
  Slot::Judged {
    verdict: Verdict::Confirmed,
    at,
  }
}

/// A claim runs through the compiled core: the owner's checks, the
/// worker's refused acts, the verifier's records, the end.
#[test]
fn a_claim_is_verified_only_by_the_verifiers_records_on_the_final_state() {
  let empty = Acceptance::default();
  let (admitted, set) = act(Actor::Owner, Op::Assign { checks: 2 }, &empty).expect("assign");
  assert!(admitted);
  assert_eq!(
    set,
    Acceptance {
      revision: 1,
      slots: vec![Slot::Open, Slot::Open],
      claimed: false,
      tries: 0,
    }
  );
  // The worker cannot drop its checks nor record a verdict.
  assert_eq!(
    act(Actor::Worker, Op::Assign { checks: 0 }, &set).expect("assign"),
    (false, set.clone())
  );
  let record = |index, verdict, at| Op::Record {
    revision: 1,
    index,
    verdict,
    at,
  };
  assert_eq!(
    act(Actor::Worker, record(0, Verdict::Confirmed, 7), &set).expect("record"),
    (false, set.clone())
  );
  let (_, claimed) = act(Actor::Worker, Op::Claim, &set).expect("claim");
  assert_eq!(
    advance(7, 3, &claimed).expect("advance").0,
    Action::Run { index: 0 }
  );
  let (_, first) =
    act(Actor::Verifier, record(0, Verdict::Confirmed, 7), &claimed).expect("record");
  assert_eq!(
    advance(7, 3, &first).expect("advance").0,
    Action::Run { index: 1 }
  );
  let (_, both) = act(Actor::Verifier, record(1, Verdict::Confirmed, 7), &first).expect("record");
  let (action, ended) = advance(7, 3, &both).expect("advance");
  // Programs run unconfined: every check confirmed is "checks
  // passed, unconfined", never verified.
  assert_eq!(action, Action::End(Label::Passed));
  assert_eq!(
    ended,
    Acceptance {
      revision: 1,
      slots: vec![confirmed(7), confirmed(7)],
      claimed: false,
      tries: 0,
    }
  );
  // The worker's next effect makes the verdicts stale.
  assert_eq!(label(7, &ended.slots).expect("label"), Label::Passed);
  assert_eq!(label(8, &ended.slots).expect("label"), Label::Unverified);
  assert_eq!(exit(0, 7, &ended.slots).expect("exit"), 0);
  assert_eq!(exit(0, 8, &ended.slots).expect("exit"), 1);
  assert_eq!(exit(0, 8, &[]).expect("exit"), 0);
}

/// A refuted claim goes back to the worker up to the cap, then ends
/// failed.
#[test]
fn a_refuted_claim_returns_then_ends_failed() {
  let refuted = Acceptance {
    revision: 1,
    slots: vec![Slot::Judged {
      verdict: Verdict::Refuted,
      at: 4,
    }],
    claimed: true,
    tries: 0,
  };
  let (action, back) = advance(4, 1, &refuted).expect("advance");
  assert_eq!(action, Action::Return);
  assert_eq!(
    back,
    Acceptance {
      claimed: false,
      tries: 1,
      ..refuted.clone()
    }
  );
  let (_, again) = act(Actor::Worker, Op::Claim, &back).expect("claim");
  let (action, ended) = advance(4, 1, &again).expect("advance");
  assert_eq!(action, Action::End(Label::Failed));
  assert_eq!(
    ended,
    Acceptance {
      claimed: false,
      tries: 0,
      ..refuted
    }
  );
}

/// Whether a final answer is a claim comes from the compiled core.
#[test]
fn the_core_says_when_an_answer_is_a_claim() {
  let plain = AnswerFacts {
    held: false,
    checked: true,
    claimed: false,
    ended: false,
  };
  assert_eq!(
    [
      claims(plain),
      claims(AnswerFacts {
        held: true,
        ..plain
      }),
      claims(AnswerFacts {
        checked: false,
        ..plain
      }),
      claims(AnswerFacts {
        ended: true,
        ..plain
      }),
      claims(AnswerFacts {
        claimed: true,
        ended: true,
        ..plain
      }),
      claims(AnswerFacts {
        held: true,
        claimed: true,
        ..plain
      }),
    ]
    .map(|claim| claim.expect("a decision")),
    [true, false, false, false, true, false]
  );
}

/// The verdicts of evidence come from the compiled core.
#[test]
fn the_core_grades_the_evidence() {
  assert_eq!(
    [
      grade_command(0, true, Evidence::Exited(0)),
      grade_command(0, true, Evidence::Exited(101)),
      grade_command(3, true, Evidence::Exited(3)),
      grade_command(0, false, Evidence::Exited(0)),
      grade_command(0, true, Evidence::TimedOut),
      grade_command(0, true, Evidence::SpawnFailed),
      grade_command(0, true, Evidence::NoStatus),
      grade_command(0, true, Evidence::Cancelled),
      grade_until(Evidence::Exited(0)),
      grade_until(Evidence::Exited(1)),
      grade_until(Evidence::Exited(2)),
      grade_until(Evidence::Exited(127)),
      grade_judge(Answer::Yes),
      grade_judge(Answer::No),
      grade_judge(Answer::Unreadable),
      grade_judge(Answer::Unavailable),
      grade_judge(Answer::Stopped),
    ]
    .map(|verdict| verdict.expect("a verdict")),
    [
      Verdict::Confirmed,
      Verdict::Refuted,
      Verdict::Confirmed,
      Verdict::Refuted,
      Verdict::Broken,
      Verdict::Broken,
      Verdict::Broken,
      Verdict::Unjudged,
      Verdict::Confirmed,
      Verdict::Refuted,
      Verdict::Refuted,
      Verdict::Broken,
      Verdict::Confirmed,
      Verdict::Refuted,
      Verdict::Broken,
      Verdict::Broken,
      Verdict::Unjudged,
    ]
  );
}
