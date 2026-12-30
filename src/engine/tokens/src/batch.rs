use rayon::prelude::*;

use crate::utok::Encoding;

pub(crate) const PARALLEL_BATCH_MIN: usize = 16;

#[must_use]
pub fn count_batch(encoding: Encoding, texts: &[&str]) -> u64 {
  if texts.len() >= PARALLEL_BATCH_MIN {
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
