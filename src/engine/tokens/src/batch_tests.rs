use super::{PARALLEL_BATCH_MIN, count_batch};
use crate::utok::Encoding;

/// Both the serial and the parallel path sum the per-fragment counts.
#[test]
fn batch_sums_independent_fragment_counts() {
  let fragments = ["hello world", "fn main() {}", "中文文本", "", "  \n\t"];
  let code = "fn main() {}".repeat(64);
  for encoding in [Encoding::O200kBase, Encoding::ClaudeV5Sonnet, Encoding::Jev] {
    let serial: Vec<&str> = fragments.to_vec();
    let small: Vec<&str> = fragments
      .iter()
      .copied()
      .cycle()
      .take(PARALLEL_BATCH_MIN * 2)
      .collect();
    let mut skewed = small.clone();
    skewed.push(code.as_str());
    let parallel = [code.as_str(); PARALLEL_BATCH_MIN];
    for texts in [&serial[..], &small, &skewed, &parallel] {
      let want: u64 = texts.iter().map(|t| u64::from(encoding.count(t))).sum();
      assert_eq!(count_batch(encoding, texts), want, "{encoding:?}");
    }
  }
}

/// Fragments count independently: the sum is not the joined count.
#[test]
fn batch_does_not_join_fragments() {
  let texts = ["hel", "lo"];
  assert_eq!(count_batch(Encoding::O200kBase, &texts), 2);
  assert_eq!(Encoding::O200kBase.count("hello"), 1);
}
