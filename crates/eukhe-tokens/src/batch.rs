use rayon::prelude::*;

use crate::utok::Encoding;

/// Scheduling a Rayon job costs more than tokenizing a small prompt batch,
/// so smaller batches count on the calling thread; large batches amortize
/// the pool handoff across enough independent strings.
pub(crate) const PARALLEL_BATCH_MIN: usize = 16;

/// Total tokens of `texts` under `encoding`: the sum of each fragment's
/// independent [`Encoding::count`] (fragments are never joined, so no
/// merge crosses a fragment boundary).
///
/// Batches of at least 16 fragments count in parallel on the global Rayon
/// pool; smaller batches count serially.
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
