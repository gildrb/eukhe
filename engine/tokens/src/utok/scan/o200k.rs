use super::{cased_word_end, cls, newline, non_word_end};
use crate::utok::utf::Unit;

pub(crate) fn next_piece<U: Unit>(units: &[U], pos: usize) -> usize {
  cased_word_end(units, pos, cls::in_upper_set, cls::in_lower_set)
    .unwrap_or_else(|| non_word_end(units, pos, |c| newline(c) || c == '/'))
}
