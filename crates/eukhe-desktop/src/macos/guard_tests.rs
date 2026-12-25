use super::*;

fn psn(low: u32) -> Psn {
  Psn::for_test(low)
}

#[test]
fn the_guard_sends_back_an_app_the_input_brought_forward() {
  let user = psn(1);
  let target = (psn(2), Some(42));
  assert_eq!(
    decide((user, Some(7)), user, 42, Choice::Untouched, Armed::Armed),
    Decision::Keep
  );
  assert_eq!(
    decide(target, user, 42, Choice::Untouched, Armed::Armed),
    Decision::Restore
  );
}

#[test]
fn the_users_own_pick_disarms_the_guard_and_marks_a_visit() {
  let user = psn(1);
  let target = (psn(2), Some(42));
  let third = (psn(3), Some(9));
  assert_eq!(
    decide(target, user, 42, Choice::Chose, Armed::Armed),
    Decision::Disarm { visited: true }
  );
  assert_eq!(
    decide(third, user, 42, Choice::Chose, Armed::Armed),
    Decision::Disarm { visited: false }
  );
  // Once disarmed it never fights the user again.
  assert_eq!(
    decide(target, user, 42, Choice::Untouched, Armed::Disarmed),
    Decision::Disarm { visited: true }
  );
}
