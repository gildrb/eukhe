use std::cell::Cell;

use super::*;

fn unknown(_: Pid) -> Option<StartTime> {
  None
}

/// A clock that the waits advance.
struct Clock {
  start: Instant,
  offset: Cell<Duration>,
}

impl Clock {
  fn new() -> Self {
    Self {
      start: Instant::now(),
      offset: Cell::new(Duration::ZERO),
    }
  }

  fn now(&self) -> Instant {
    self.start + self.offset.get()
  }

  /// A wait that advances this clock instead of sleeping.
  fn wait(&self) -> impl FnMut(Duration) -> Result<(), Error> + '_ {
    |by| {
      self.offset.set(self.offset.get() + by);
      Ok(())
    }
  }
}

#[test]
fn input_into_an_app_the_user_just_used_waits_then_refuses() {
  let inputs = Arc::new(UserInputs::new(unknown));
  let clock = Clock::new();
  inputs.touch(Pid(9), "Notes");
  inputs.record(Pid(9), clock.now());
  let refused = inputs
    .admit(Pid(9), || clock.now(), clock.wait())
    .map(|_| ());
  assert_eq!(
    refused,
    Err(Error::from(Intervention::Used {
      app: "Notes".to_owned(),
      idle: QUIET
    }))
  );
  inputs.read(Pid(9), clock.now());
  assert!(inputs.admit(Pid(9), || clock.now(), clock.wait()).is_ok());
}

#[test]
fn a_press_during_input_stops_it() {
  let inputs = Arc::new(UserInputs::new(unknown));
  let clock = Clock::new();
  inputs.touch(Pid(3), "Mail");
  let watch = inputs
    .admit(Pid(3), || clock.now(), clock.wait())
    .unwrap_or_else(|error| panic!("{error}"));
  assert_eq!(watch.check_press(Sent::Nothing), Ok(()));
  inputs.record(Pid(3), clock.now());
  assert_eq!(
    watch.check_press(Sent::Some),
    Err(Error::Unverified(Unverified::Interrupted(
      Interruption::UserInput {
        app: "Mail".to_owned()
      }
    )))
  );
}

#[test]
fn a_takeover_waits_for_the_user_to_pause_everywhere() {
  let inputs = UserInputs::new(unknown);
  let clock = Clock::new();
  inputs.pressed(clock.now());
  let presses = inputs.pause_before_takeover(
    clock.now() + QUIET * 2,
    || clock.now(),
    || Held::Released,
    clock.wait(),
  );
  assert_eq!(presses, Ok(1));
  assert_eq!(clock.offset.get(), QUIET);
  inputs.pressed(clock.now());
  assert_eq!(
    inputs.pause_before_takeover(clock.now(), || clock.now(), || Held::Released, clock.wait(),),
    Err(Error::from(Intervention::StillActive {
      idle: Duration::ZERO
    }))
  );
}
