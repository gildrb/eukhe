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
mod tests {
  use super::*;

  #[test]
  fn the_core_keeps_the_history_before_the_transcript() {
    assert_eq!(
      [
        history_lines(10, 3, &[0, 4, 6, 7]),
        history_lines(10, 3, &[0, 8]),
        history_lines(5, 9, &[0, 1]),
        history_lines(10, 0, &[0, 4, 8]),
        history_lines(10, 3, &[8, 0]),
        history_lines(4, 0, &[]),
      ],
      [3, 1, 0, 3, 0, 0]
    );
  }
}
