use crate::wire::{saturate, Writer};
use crate::Entry;

#[must_use]
pub fn history_lines(through: u64, verbatim: u64, starts: &[u64]) -> usize {
  let mut request = Writer::new();
  request
    .count(starts.len() + 2)
    .nat(saturate(through))
    .nat(saturate(verbatim));
  for &start in starts {
    request.nat(saturate(start));
  }
  Entry::Thread.evaluate(&mut request, crate::wire::read_count)
}

#[cfg(test)]
#[path = "thread_tests.rs"]
mod tests;
