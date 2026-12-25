use crate::wire::Writer;
use crate::Entry;

/// What the provider offers a forced call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer {
  /// The provider has a native forced tool choice.
  pub native: bool,
  /// Setting it costs no prompt-cache invalidation.
  pub free: bool,
}

/// A reply to a request of a forced call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
  /// The reply called the forced tool.
  Called,
  /// The reply went without the call.
  Missed,
}

/// What follows a reply to a forced call (`Next`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
  /// The model called the tool: the reply goes on as any other.
  Called,
  /// The reply went without the call and a retry remains.
  Retry,
  /// The last request went without the call: the forced call fails.
  Failed,
}

/// Whether request `attempt` (0: the first) of a forced call sets the
/// native forced choice (`flag`).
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

/// The step after `reply`, the reply to request `attempt` (0: the first)
/// of a forced call with `retries` retries (`after`).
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
#[path = "infer_force_tests.rs"]
mod tests;
