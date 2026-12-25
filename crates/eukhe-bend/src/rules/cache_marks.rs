use crate::wire::{saturate, Writer};
use crate::Entry;

/// The error text of a request that marks `marked` user text blocks, when
/// that is more than one request may carry.
#[must_use]
pub fn excess(marked: usize) -> Option<String> {
  let mut request = Writer::new();
  request.tag(0).nat(saturate(marked));
  Entry::CacheMarks.evaluate(&mut request, crate::wire::read_optional_string)
}

/// Which of the optional marks `wants` (in the provider's priority order)
/// the request carries after `placed` marks on its messages.
#[must_use]
pub fn grant<const N: usize>(placed: usize, wants: [bool; N]) -> [bool; N] {
  let mut request = Writer::new();
  request.tag(1).nat(saturate(placed)).count(N);
  for want in wants {
    request.bool(want);
  }
  Entry::CacheMarks.evaluate(&mut request, |reader| {
    reader.array("one answer per wanted mark", crate::wire::read_bool)
  })
}

#[cfg(test)]
#[path = "cache_marks_tests.rs"]
mod tests;
