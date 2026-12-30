use super::*;
use crate::preferences::theme::ColorMode;
use eukhe_types::acceptance::{AcceptanceCheck, AttackMark, AttackOutcome, CheckResult, CheckSpec};

#[test]
fn only_a_current_counterexample_turns_the_uncertified_warning_into_an_error() {
  let theme = Theme::builtin("forge", ColorMode::TrueColor);
  let mut state = AcceptanceState {
    label: AcceptanceLabel::ChecksPassedNotCertified,
    state: 1,
    checks: vec![AcceptanceCheck {
      spec: CheckSpec::Intent { model: None },
      protected: Vec::new(),
      result: Some(CheckResult {
        verdict: CheckVerdict::Confirmed,
        at: 1,
        summary: String::new(),
        evidence: String::new(),
        judged_at: 1,
      }),
      strength: None,
    }],
    ..AcceptanceState::default()
  };
  let segment = |state: &AcceptanceState| {
    Verification::of(state).map(|verification| verification_segment(verification, &theme))
  };
  let warning = Some(vec![
    theme.fg(ThemeColor::Warning, "checks passed, not certified 1/1")
  ]);
  assert_eq!(segment(&state), warning);
  let attack = |outcome| AttackMark {
    outcome,
    at: 1,
    path: String::new(),
    witness: "double(2)".into(),
    required: "4".into(),
    got: "5".into(),
    note: String::new(),
    attacked_at: 1,
  };
  state.attacks.push(attack(AttackOutcome::Survived));
  assert_eq!(segment(&state), warning);
  state.attacks.push(attack(AttackOutcome::Fails));
  assert_eq!(
    segment(&state),
    Some(vec![theme.fg(ThemeColor::Error, "counterexample found 1/1")])
  );
  state.state += 1;
  assert_eq!(
    segment(&state),
    Some(vec![
      theme.fg(ThemeColor::Warning, "checks passed, not certified 0/1"),
    ])
  );
}
