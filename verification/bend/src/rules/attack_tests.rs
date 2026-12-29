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
  let run = |ran, passes, differs, agrees| {
    outcome(Run {
      ran,
      passes,
      differs,
      agrees,
    })
    .expect("the core answers")
  };
  assert_eq!(run(true, true, true, Some(true)), Outcome::Survived);
  assert_eq!(run(true, false, true, Some(true)), Outcome::Clean);
  assert_eq!(run(true, true, false, Some(true)), Outcome::Clean);
  assert_eq!(run(true, true, true, Some(false)), Outcome::Clean);
  assert_eq!(run(true, true, true, None), Outcome::Unrun);
  assert_eq!(run(false, true, true, Some(true)), Outcome::Unrun);
}

#[test]
fn a_survivor_takes_done_away_and_two_clean_attacks_certify_judges() {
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
    Label::Passed
  );
  let slots = [Slot::Judged {
    verdict: Verdict::Confirmed,
    at: now,
  }];
  assert_eq!(exit(0, now, &slots, &[strong(now)], &[]).unwrap(), 0);
  assert_eq!(
    exit(0, now, &slots, &[strong(now)], &[Outcome::Survived]).unwrap(),
    3
  );
  assert_eq!(
    exit(1, now, &slots, &[strong(now)], &[Outcome::Survived]).unwrap(),
    1
  );
}
