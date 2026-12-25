use super::{cls, digits_end, newline, punct_end, run_end, word_end, ws_end};
use crate::utok::utf::Unit;

/// Split `units` into pieces of the full three-stage chain, in order,
/// covering the input exactly.
pub(crate) fn for_each_piece<U: Unit>(units: &[U], f: &mut impl FnMut(&[U])) {
  isolated(units, digits_end, &mut |p1: &[U]| {
    isolated(p1, cjk_end, &mut |p2: &[U]| {
      isolated(p2, main_end, f);
    });
  });
}

/// One `Split(Isolated)` stage: `matcher` returns the end of a match
/// starting exactly at the given offset (or `None`); matches become
/// pieces, unmatched gaps between them survive as pieces too.
fn isolated<U: Unit>(
  piece: &[U],
  matcher: impl Fn(&[U], usize) -> Option<usize>,
  f: &mut impl FnMut(&[U]),
) {
  let mut gap = 0;
  let mut pos = 0;
  while pos < piece.len() {
    match matcher(piece, pos) {
      Some(end) => {
        debug_assert!(
          pos < end && end <= piece.len(),
          "utoken: stage matcher must advance within bounds"
        );
        if pos > gap {
          f(&piece[gap..pos]);
        }
        f(&piece[pos..end]);
        pos = end;
        gap = end;
      }
      None => pos += U::decode(piece, pos).1,
    }
  }
  if gap < piece.len() {
    f(&piece[gap..]);
  }
}

/// `[一-龥぀-ゟ゠-ヿ]`.
#[inline]
const fn is_cjk(c: char) -> bool {
  matches!(c as u32, 0x3040..=0x30FF | 0x4E00..=0x9FA5)
}

/// Stage 2: `[一-龥぀-ゟ゠-ヿ]+` at `pos`.
fn cjk_end<U: Unit>(units: &[U], pos: usize) -> Option<usize> {
  let i = run_end(units, pos, is_cjk);
  (i > pos).then_some(i)
}

/// Stage 3 alternates in leftmost-first order at `pos`; `None` on a gap
/// codepoint (e.g. digits, which stage 3 has no alternate for).
fn main_end<U: Unit>(units: &[U], pos: usize) -> Option<usize> {
  let (c, n) = U::decode(units, pos);

  // `[ascii punct][A-Za-z]+`
  if c.is_ascii_punctuation() {
    let i = run_end(units, pos + n, |c| c.is_ascii_alphabetic());
    if i > pos + n {
      return Some(i);
    }
  }

  // Letter and mark runs exclude punctuation and symbols from their
  // prefix, the same class that forms the punctuation alternate.
  word_end(units, pos, cls::letter_or_mark, cls::is_punct_symbol)
    .or_else(|| punct_end(units, pos, cls::is_punct_symbol, newline))
    .or_else(|| ws_end(units, pos))
}

#[cfg(test)]
#[allow(
  clippy::cast_possible_truncation,
  reason = "test PRNG output and fixture ids narrow on purpose"
)]
#[path = "deepseek_tests.rs"]
mod tests;
