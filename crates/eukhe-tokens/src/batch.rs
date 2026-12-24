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
mod tests {
  use super::{PARALLEL_BATCH_MIN, count_batch};
  use crate::utok::Encoding;

  #[test]
  fn batch_sums_independent_fragment_counts() {
    let fragments = ["hello world", "fn main() {}", "中文文本", "", "  \n\t"];
    for encoding in [Encoding::O200kBase, Encoding::ClaudeV5Sonnet, Encoding::Jev] {
      let serial: Vec<&str> = fragments.to_vec();
      let parallel: Vec<&str> = fragments
        .iter()
        .copied()
        .cycle()
        .take(PARALLEL_BATCH_MIN * 2)
        .collect();
      for texts in [serial, parallel] {
        let want: u64 = texts.iter().map(|t| u64::from(encoding.count(t))).sum();
        assert_eq!(count_batch(encoding, &texts), want, "{encoding:?}");
      }
    }
  }

  #[test]
  fn batch_does_not_join_fragments() {
    let texts = ["hel", "lo"];
    assert_eq!(count_batch(Encoding::O200kBase, &texts), 2);
    assert_eq!(Encoding::O200kBase.count("hello"), 1);
  }
}
