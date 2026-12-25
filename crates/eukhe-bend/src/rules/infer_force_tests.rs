use super::*;

/// Each step comes from the compiled core: the first request sets the
/// flag only when it is free, a retry whenever the provider has one; a
/// miss retries within the retries and fails past them.
#[test]
fn the_forced_call_steps_come_from_the_compiled_core() {
  let offer = Offer {
    native: true,
    free: false,
  };
  assert_eq!(
    (
      flag(0, offer),
      flag(1, offer),
      after(0, 1, Reply::Missed),
      after(1, 1, Reply::Missed),
      after(1, 1, Reply::Called),
    ),
    (false, true, Step::Retry, Step::Failed, Step::Called)
  );
}
