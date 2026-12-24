pub(crate) mod cl100k;
pub(crate) mod deepseek;
pub(crate) mod kimi;
pub(crate) mod o200k;
pub(crate) mod qwen;

use crate::utok::utf::Unit;

pub(crate) mod cls {
  use crate::utok::ucd::{
    CategoryGroup, GeneralCategory as GC, GeneralCategoryGroup as GCG, Script, Ucd,
  };

  #[inline]
  pub(crate) fn category(c: char) -> GC {
    c.general_category()
  }

  #[inline]
  pub(crate) fn group(c: char) -> GCG {
    c.general_category_group()
  }

  #[inline]
  pub(crate) fn is_letter(c: char) -> bool {
    if c.is_ascii() {
      return c.is_ascii_alphabetic();
    }
    group(c) == GCG::Letter
  }

  #[inline]
  pub(crate) fn is_number(c: char) -> bool {
    if c.is_ascii() {
      return c.is_ascii_digit();
    }
    group(c) == GCG::Number
  }

  #[inline]
  pub(crate) fn is_mark(c: char) -> bool {
    !c.is_ascii() && group(c) == GCG::Mark
  }

  #[inline]
  pub(super) fn letter_or_mark(c: char) -> bool {
    is_letter(c) || is_mark(c)
  }

  #[inline]
  pub(super) fn punctuation(c: char) -> bool {
    !is_ws(c) && !is_letter(c) && !is_number(c)
  }

  #[inline]
  pub(crate) fn is_punct_symbol(c: char) -> bool {
    matches!(group(c), GCG::Punctuation | GCG::Symbol)
  }

  #[inline]
  pub(crate) const fn is_ws(c: char) -> bool {
    c.is_whitespace()
  }

  #[inline]
  pub(crate) fn is_han(c: char) -> bool {
    !c.is_ascii() && c.script() == Script::Han
  }
  #[inline]
  pub(crate) fn in_upper_set(c: char) -> bool {
    if c.is_ascii() {
      return c.is_ascii_uppercase();
    }
    let cat = category(c);
    matches!(
      cat,
      GC::UppercaseLetter | GC::TitlecaseLetter | GC::ModifierLetter | GC::OtherLetter
    ) || cat.group() == GCG::Mark
  }

  #[inline]
  pub(crate) fn in_lower_set(c: char) -> bool {
    if c.is_ascii() {
      return c.is_ascii_lowercase();
    }
    let cat = category(c);
    matches!(
      cat,
      GC::LowercaseLetter | GC::ModifierLetter | GC::OtherLetter
    ) || cat.group() == GCG::Mark
  }
}

#[inline]
pub(crate) fn decode_at<U: Unit>(units: &[U], i: usize) -> Option<(char, usize)> {
  (i < units.len()).then(|| U::decode(units, i))
}

pub(crate) fn contraction_end<U: Unit>(units: &[U], pos: usize) -> usize {
  let Some(('\'', n0)) = decode_at(units, pos) else {
    return pos;
  };
  let Some((c1, n1)) = decode_at(units, pos + n0) else {
    return pos;
  };
  let one = pos + n0 + n1;
  match c1 {
    's' | 'S' | '\u{17f}' | 't' | 'T' | 'm' | 'M' | 'd' | 'D' => one,
    'r' | 'R' | 'v' | 'V' if let Some(('e' | 'E', n2)) = decode_at(units, one) => one + n2,
    'l' | 'L' if let Some(('l' | 'L', n2)) = decode_at(units, one) => one + n2,
    _ => pos,
  }
}

pub(crate) fn digits_end<U: Unit>(units: &[U], pos: usize) -> Option<usize> {
  let mut i = pos;
  for _ in 0..3 {
    match decode_at(units, i) {
      Some((c, n)) if cls::is_number(c) => i += n,
      _ => break,
    }
  }
  (i > pos).then_some(i)
}

#[inline]
fn run_end<U: Unit>(units: &[U], mut pos: usize, accept: impl Fn(char) -> bool) -> usize {
  while let Some((c, len)) = decode_at(units, pos) {
    if !accept(c) {
      break;
    }
    pos += len;
  }
  pos
}

#[inline]
fn word_end<U: Unit>(
  units: &[U],
  pos: usize,
  letter: impl Fn(char) -> bool,
  excluded_prefix: impl Fn(char) -> bool,
) -> Option<usize> {
  let (first, len) = U::decode(units, pos);
  let in_run = letter(first);
  if !in_run && (newline(first) || excluded_prefix(first)) {
    return None;
  }
  let end = run_end(units, pos + len, letter);
  (in_run || end > pos + len).then_some(end)
}

#[inline]
fn cased_word_end<U: Unit>(
  units: &[U],
  pos: usize,
  upper: impl Fn(char) -> bool,
  lower: impl Fn(char) -> bool,
) -> Option<usize> {
  let (first, len) = U::decode(units, pos);
  let mut start = pos;
  if !cls::letter_or_mark(first) {
    if newline(first) || cls::is_number(first) {
      return None;
    }
    start += len;
  }
  let mut upper_end = start;
  let mut last_shared_end = None;
  while let Some((c, len)) = decode_at(units, upper_end) {
    if !upper(c) {
      break;
    }
    upper_end += len;
    if lower(c) {
      last_shared_end = Some(upper_end);
    }
  }
  let lower_end = run_end(units, upper_end, lower);
  let end = if lower_end > upper_end {
    lower_end
  } else {
    last_shared_end.unwrap_or(upper_end)
  };
  (end > start).then(|| contraction_end(units, end))
}

#[inline]
fn punct_end<U: Unit>(
  units: &[U],
  pos: usize,
  punctuation: impl Fn(char) -> bool,
  tail: impl Fn(char) -> bool,
) -> Option<usize> {
  let start = match U::decode(units, pos) {
    (' ', len) => pos + len,
    _ => pos,
  };
  let end = run_end(units, start, punctuation);
  (end > start).then(|| run_end(units, end, tail))
}

#[inline]
pub(crate) const fn newline(c: char) -> bool {
  matches!(c, '\r' | '\n')
}

#[inline]
fn non_word_end<U: Unit>(units: &[U], pos: usize, tail: impl Fn(char) -> bool) -> usize {
  digits_end(units, pos)
    .or_else(|| punct_end(units, pos, cls::punctuation, tail))
    .or_else(|| ws_end(units, pos))
    .unwrap_or_else(|| pos + U::decode(units, pos).1)
}

pub(crate) fn ws_end<U: Unit>(units: &[U], pos: usize) -> Option<usize> {
  let mut i = pos;
  let mut last_nl_end = None;
  let mut last_len = 0;
  let mut cps = 0usize;
  while let Some((c, n)) = decode_at(units, i) {
    if !cls::is_ws(c) {
      break;
    }
    i += n;
    if newline(c) {
      last_nl_end = Some(i);
    }
    last_len = n;
    cps += 1;
  }
  if cps == 0 {
    return None;
  }
  if let Some(e) = last_nl_end {
    return Some(e);
  }
  if i == units.len() {
    return Some(i);
  }
  Some(if cps > 1 { i - last_len } else { i })
}

#[cfg(test)]
mod tests {
  use regex::Regex;

  use super::cls;
  use crate::utok::ucd::{GeneralCategoryGroup as GCG, UCD_VERSION};

  #[test]
  fn class_pin_tracks_ucd_generation() {
    assert_eq!(
      UCD_VERSION,
      [(16, 0, 0), (16, 0, 0)],
      "UCD generation moved: GC and Script must resolve against UCD 16.0.0"
    );
  }

  fn reference_members(all: &str, pattern: &str) -> Vec<bool> {
    let re = Regex::new(pattern).unwrap();
    let mut set = vec![false; 0x11_0000];
    for m in re.find_iter(all) {
      for c in m.as_str().chars() {
        set[c as usize] = true;
      }
    }
    set
  }

  type Class = (&'static str, fn(char) -> bool);

  #[test]
  fn classes_match_reference_regex_on_every_scalar() {
    let all: String = (0..0x11_0000u32).filter_map(char::from_u32).collect();
    let classes: [Class; 8] = [
      (r"\p{L}", cls::is_letter),
      (r"\p{N}", cls::is_number),
      (r"\p{M}", cls::is_mark),
      (r"\s", cls::is_ws),
      (r"\p{Han}", cls::is_han),
      (r"[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}]", cls::in_upper_set),
      (r"[\p{Ll}\p{Lm}\p{Lo}\p{M}]", cls::in_lower_set),
      (r"[\p{P}\p{S}]", |c| {
        matches!(cls::group(c), GCG::Punctuation | GCG::Symbol)
      }),
    ];
    for (pattern, ours) in classes {
      let theirs = reference_members(&all, pattern);
      let mut bad = Vec::new();
      for c in (0..0x11_0000u32).filter_map(char::from_u32) {
        if ours(c) != theirs[c as usize] {
          bad.push(c as u32);
        }
      }
      assert!(
        bad.is_empty(),
        "{pattern}: {} scalars diverge, first: {:04X?}",
        bad.len(),
        &bad[..bad.len().min(8)]
      );
    }
  }
}
