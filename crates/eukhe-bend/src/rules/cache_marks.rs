use crate::wire::{saturate, Writer};
use crate::Entry;

#[must_use]
pub fn excess(marked: usize) -> Option<String> {
  let mut request = Writer::new();
  request.tag(0).nat(saturate(marked));
  Entry::CacheMarks.evaluate(&mut request, crate::wire::read_optional_string)
}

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
mod tests {
  use super::*;

  #[test]
  fn the_core_decides_the_cache_marks() {
    assert_eq!(
      (
        grant(1, [true, false, true, true, true]),
        excess(3),
        excess(4)
      ),
      (
        [true, false, true, true, false],
        None,
        Some(
          "Too many cache breakpoints: the request marks 4 blocks, at most 3 are allowed"
            .to_owned()
        )
      )
    );
  }
}
