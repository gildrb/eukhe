use super::{cased_word_end, cls, newline, non_word_end, run_end};
use crate::utok::utf::Unit;

/// Class A: `[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}&&[^\p{Han}]]`.
#[inline]
fn in_a(c: char) -> bool {
  cls::in_upper_set(c) && !cls::is_han(c)
}

/// Class B: `[\p{Ll}\p{Lm}\p{Lo}\p{M}&&[^\p{Han}]]`.
#[inline]
fn in_b(c: char) -> bool {
  cls::in_lower_set(c) && !cls::is_han(c)
}

/// END unit offset of the piece starting at `pos` (`pos < end <= len`).
/// The alternates cover every Unicode scalar, so a piece always exists.
pub(crate) fn next_piece<U: Unit>(units: &[U], pos: usize) -> usize {
  let (c0, l0) = U::decode(units, pos);

  // 1: [\p{Han}]+
  if cls::is_han(c0) {
    return run_end(units, pos + l0, cls::is_han);
  }

  cased_word_end(units, pos, in_a, in_b).unwrap_or_else(|| non_word_end(units, pos, newline))
}

#[cfg(test)]
#[allow(
  clippy::cast_possible_truncation,
  reason = "test PRNG output and fixture ids narrow on purpose"
)]
#[path = "kimi_tests.rs"]
mod tests;
