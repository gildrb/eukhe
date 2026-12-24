use super::{cls, contraction_end, newline, non_word_end, word_end};
use crate::utok::utf::Unit;

/// End of the piece starting at `pos` (`pos < units.len()`).
pub(crate) fn next_piece<U: Unit>(units: &[U], pos: usize) -> usize {
  let e = contraction_end(units, pos);
  if e > pos {
    return e;
  }
  word_end(units, pos, cls::is_letter, cls::is_number)
    .unwrap_or_else(|| non_word_end(units, pos, newline))
}
