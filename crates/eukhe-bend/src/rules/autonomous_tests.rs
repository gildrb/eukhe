use super::*;

fn facts(checks: Checks, budget: Budget, reading: Reading) -> Facts {
  Facts {
    mode: Mode::Autonomous,
    answer: Answer::Settled,
    checks,
    budget,
    reading,
  }
}

/// Every spelling Rust writes reads back as the core's step.
#[test]
fn the_core_answers_each_step() {
  let cases = [
    (
      facts(Checks::Unchecked, Budget::Working, Reading::Unread),
      Step::Continue,
    ),
    (
      facts(Checks::Returned, Budget::Working, Reading::Unread),
      Step::Hold,
    ),
    (
      facts(Checks::Ended(Label::Passed), Budget::Short, Reading::Left),
      Step::Stop(Cause::Checks(Label::Passed)),
    ),
    (
      facts(Checks::Ended(Label::Failed), Budget::Working, Reading::Left),
      Step::Stop(Cause::Checks(Label::Failed)),
    ),
    (
      facts(Checks::Unchecked, Budget::Short, Reading::Unread),
      Step::Stop(Cause::Budget),
    ),
    (
      Facts {
        answer: Answer::Broken,
        ..facts(Checks::Unchecked, Budget::Working, Reading::Unread)
      },
      Step::Off,
    ),
    (
      Facts {
        mode: Mode::Attended,
        ..facts(Checks::Unchecked, Budget::Working, Reading::Unread)
      },
      Step::Off,
    ),
    (
      facts(
        Checks::Ended(Label::Passed),
        Budget::Working,
        Reading::Unread,
      ),
      Step::Ask,
    ),
    (
      facts(
        Checks::Ended(Label::Verified),
        Budget::Working,
        Reading::Left,
      ),
      Step::Finish,
    ),
    (
      facts(
        Checks::Ended(Label::Passed),
        Budget::Working,
        Reading::Finished,
      ),
      Step::Stop(Cause::Checks(Label::Passed)),
    ),
    (
      facts(
        Checks::Ended(Label::Verified),
        Budget::Working,
        Reading::Unjudged,
      ),
      Step::Stop(Cause::Checks(Label::Verified)),
    ),
  ];
  let got: Vec<Step> = cases.iter().map(|(f, _)| step(*f).unwrap()).collect();
  let want: Vec<Step> = cases.iter().map(|(_, s)| *s).collect();
  assert_eq!(got, want);
}
