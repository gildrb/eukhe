use super::{cls, contraction_end, newline, punct_end, word_end, ws_end};
use crate::utok::utf::Unit;

/// End of the piece starting at `pos` (`pos < units.len()`).
pub(crate) fn next_piece<U: Unit>(units: &[U], pos: usize) -> usize {
  let e = contraction_end(units, pos);
  if e > pos {
    return e;
  }
  if let Some(end) = word_end(units, pos, cls::letter_or_mark, cls::is_number) {
    return end;
  }
  let (c, n) = U::decode(units, pos);
  if cls::is_number(c) {
    // `\p{N}`: exactly one codepoint.
    return pos + n;
  }
  let punctuation = |c| cls::punctuation(c) && !cls::is_mark(c);
  punct_end(units, pos, punctuation, newline)
    .or_else(|| ws_end(units, pos))
    .unwrap_or(pos + n)
}

#[cfg(test)]
#[allow(
  clippy::cast_possible_truncation,
  reason = "test PRNG output and fixture ids narrow on purpose"
)]
#[path = "qwen_tests.rs"]
mod tests;
