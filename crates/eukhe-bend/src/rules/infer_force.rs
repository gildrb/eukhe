use crate::wire::Writer;
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
  pub native: bool,
  pub free: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
  Called,
  Missed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
  Called,
  Retry,
  Failed,
}

#[must_use]
pub fn flag(attempt: u32, offer: Offer) -> bool {
  let mut request = Writer::new();
  request
    .tag(0)
    .nat(u64::from(attempt))
    .bool(offer.native)
    .bool(offer.free);
  Entry::InferForce.evaluate(&mut request, crate::wire::read_bool)
}

#[must_use]
pub fn after(attempt: u32, retries: u32, reply: Reply) -> Step {
  let mut request = Writer::new();
  request
    .tag(1)
    .nat(u64::from(attempt))
    .nat(u64::from(retries))
    .bool(reply == Reply::Called);
  Entry::InferForce.evaluate(&mut request, |reader| {
    reader.choice(
      "a forced call's step",
      &[Step::Called, Step::Retry, Step::Failed],
    )
  })
}

#[cfg(test)]
mod tests {
  use super::*;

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
}
