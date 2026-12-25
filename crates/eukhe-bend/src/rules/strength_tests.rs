use super::super::verify::Verdict;
use super::*;

fn needs(mark: Mark) -> Gauge {
  Gauge {
    bar: Bar::Needs { pct: 80 },
    mark,
  }
}

fn measured(caught: u64, ran: u64, at: u64) -> Mark {
  Mark::Measured {
    caught,
    ran,
    planned: ran,
    at,
  }
}

const JUDGE: Gauge = Gauge {
  bar: Bar::Exempt,
  mark: Mark::Unmeasured,
};

/// A passed claim measures its gauged checks through the compiled core,
/// then ends certified only when they caught their share of the breaks.
#[test]
fn a_passed_claim_is_done_only_when_its_checks_caught_the_breaks() {
  let open = [JUDGE, needs(Mark::Unmeasured)];
  assert_eq!(
    settle(VerifyLabel::Passed, 7, &open).expect("settle"),
    Step::Measure { index: 1 }
  );
  // The worker records nothing.
  assert_eq!(
    record(Actor::Worker, 1, measured(24, 24, 7), &open).expect("record"),
    (false, open.to_vec())
  );
  let (admitted, strong) = record(Actor::Verifier, 1, measured(23, 24, 7), &open).expect("record");
  assert!(admitted);
  assert_eq!(
    settle(VerifyLabel::Passed, 7, &strong).expect("settle"),
    Step::End(Label::Passed)
  );
  let weak = [JUDGE, needs(measured(0, 12, 7))];
  assert_eq!(
    [
      settle(VerifyLabel::Passed, 7, &weak).expect("settle"),
      settle(VerifyLabel::Failed, 7, &open).expect("settle"),
      settle(VerifyLabel::Passed, 7, &[JUDGE]).expect("settle"),
    ],
    [
      Step::End(Label::Uncertified),
      Step::End(Label::Failed),
      Step::End(Label::Uncertified),
    ]
  );
  assert_eq!(
    [
      strength(7, needs(measured(23, 24, 7))).expect("strength"),
      strength(7, needs(measured(0, 12, 7))).expect("strength"),
      strength(8, needs(measured(24, 24, 7))).expect("strength"),
      strength(7, JUDGE).expect("strength"),
    ],
    [
      Strength::Strong,
      Strength::Weak,
      Strength::Unshown,
      Strength::Free
    ]
  );
  assert_eq!(
    label(VerifyLabel::Passed, 7, &weak).expect("label"),
    Label::Uncertified
  );
}

/// A run whose checks passed without being shown to catch broken code
/// exits 3; certified it keeps its code; a failure keeps its own.
#[test]
fn an_uncertified_run_exits_three() {
  let confirmed = [Slot::Judged {
    verdict: Verdict::Confirmed,
    at: 7,
  }];
  assert_eq!(
    [
      exit(0, 7, &confirmed, &[needs(measured(0, 12, 7))]).expect("exit"),
      exit(0, 7, &confirmed, &[needs(measured(23, 24, 7))]).expect("exit"),
      exit(0, 7, &[], &[]).expect("exit"),
      exit(2, 7, &confirmed, &[needs(measured(0, 12, 7))]).expect("exit"),
    ],
    [3, 0, 0, 2]
  );
}

/// The largest numbers a gauge holds are answered (the core never
/// stops past its 48-bit numbers) with the decisions they make: a
/// share above 100 is never met, every break caught meets 100.
#[test]
fn the_largest_numbers_are_answered_with_their_decisions() {
  let all = measured(u64::MAX, u64::MAX, u64::MAX);
  let share = |pct, mark| Gauge {
    bar: Bar::Needs { pct },
    mark,
  };
  assert_eq!(
    [
      strength(u64::MAX, share(u64::MAX, measured(24, 24, u64::MAX))),
      strength(u64::MAX, share(u64::MAX, all)),
      strength(u64::MAX, share(100, all)),
    ]
    .map(|s| s.expect("strength")),
    [Strength::Weak, Strength::Weak, Strength::Strong]
  );
  let gauges = [share(u64::MAX, all)];
  let (admitted, next) = record(Actor::Verifier, 0, all, &gauges).expect("record");
  assert!(admitted);
  assert_eq!(next, [share(SHARE_MAX, all).bounded()]);
}
