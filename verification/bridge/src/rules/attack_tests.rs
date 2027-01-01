use super::super::strength::{Bar, Mark};
use super::super::verify::Verdict;
use super::*;

fn strong(now: u64) -> Gauge {
  Gauge {
    bar: Bar::Needs { pct: 80 },
    mark: Mark::Measured {
      caught: 4,
      ran: 4,
      planned: 4,
      at: now,
    },
  }
}

const JUDGE: Gauge = Gauge {
  bar: Bar::Exempt,
  mark: Mark::Unmeasured,
};

#[test]
fn an_attack_survives_only_when_it_passed_showed_wrong_and_the_judge_agreed() {
  for (run, expected) in [
    (Run::Caught, AttackOutcome::Clean),
    (Run::Matched, AttackOutcome::Clean),
    (
      Run::CurrentMismatch { agrees: Some(true) },
      AttackOutcome::Fails,
    ),
    (
      Run::ReplacementMismatch { agrees: Some(true) },
      AttackOutcome::Survived,
    ),
    (
      Run::CurrentMismatch {
        agrees: Some(false),
      },
      AttackOutcome::Clean,
    ),
    (
      Run::ReplacementMismatch {
        agrees: Some(false),
      },
      AttackOutcome::Clean,
    ),
    (Run::CurrentMismatch { agrees: None }, AttackOutcome::Unrun),
    (
      Run::ReplacementMismatch { agrees: None },
      AttackOutcome::Unrun,
    ),
  ] {
    assert_eq!(
      AttackOutcome::try_from(run).expect("the core answers"),
      expected
    );
  }
}

#[test]
fn a_survivor_vetoes_certification_and_clean_attacks_cannot_grant_it() {
  let now = 7;
  let passed = VerifyLabel::Passed;
  assert_eq!(
    label(passed, now, &[strong(now)], &[]).unwrap(),
    Label::Passed
  );
  assert_eq!(
    label(
      passed,
      now,
      &[strong(now)],
      &[Outcome::Clean, Outcome::Survived]
    )
    .unwrap(),
    Label::Uncertified
  );
  assert_eq!(
    label(passed, now, &[JUDGE], &[Outcome::Clean]).unwrap(),
    Label::Uncertified
  );
  assert_eq!(
    label(
      passed,
      now,
      &[JUDGE],
      &[Outcome::Clean, Outcome::Unrun, Outcome::Clean]
    )
    .unwrap(),
    Label::Uncertified
  );
  let slots = [Slot::Judged {
    verdict: Verdict::Confirmed,
    at: now,
  }];
  assert_eq!(exit(0, now, &slots, &[strong(now)], &[]).unwrap(), 0);
  let clean = [Outcome::Clean; 8];
  let waived = Gauge {
    bar: Bar::Waived,
    ..JUDGE
  };
  for gauge in [JUDGE, waived, strong(now - 1)] {
    assert_eq!(
      label(passed, now, &[gauge], &clean).unwrap(),
      Label::Uncertified
    );
    assert_eq!(exit(0, now, &slots, &[gauge], &clean).unwrap(), 3);
  }
  assert_eq!(exit(0, now, &slots, &[strong(now)], &clean).unwrap(), 0);
  assert_eq!(
    exit(0, now, &slots, &[strong(now)], &[Outcome::Survived]).unwrap(),
    3
  );
  assert_eq!(
    exit(1, now, &slots, &[strong(now)], &[Outcome::Survived]).unwrap(),
    1
  );
}
