use rayon::prelude::*;

use crate::utok::Encoding;

const PARALLEL_BATCH_MIN: usize = 16;

pub(crate) fn parallel_batch(
  encoding: Encoding,
  mut lengths: impl ExactSizeIterator<Item = usize>,
) -> bool {
  if lengths.len() < PARALLEL_BATCH_MIN {
    return false;
  }
  let minimum = match encoding {
    Encoding::O200kBase | Encoding::Cl100kBase => 2048,
    _ => 384,
  };
  let mut work = 0;
  lengths.any(|len| {
    work += len.min(minimum / 2);
    work >= minimum
  })
}

#[must_use]
pub fn count_batch(encoding: Encoding, texts: &[&str]) -> u64 {
  if parallel_batch(encoding, texts.iter().map(|text| text.len())) {
    texts
      .par_iter()
      .map(|text| u64::from(encoding.count(text)))
      .sum()
  } else {
    texts
      .iter()
      .map(|text| u64::from(encoding.count(text)))
      .sum()
  }
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod tests;
