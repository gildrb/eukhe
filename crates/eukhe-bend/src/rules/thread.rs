use crate::wire::{saturate, Writer};
use crate::Entry;

/// How many leading view lines a request keeps: `through` is the messages
/// the session's chat holds, `verbatim` the ones its transcript still holds
/// before the run, `starts` the first message of each view line, oldest
/// first.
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
