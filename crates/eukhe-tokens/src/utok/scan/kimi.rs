use super::{cased_word_end, cls, newline, non_word_end, run_end};
use crate::utok::utf::Unit;

#[inline]
fn in_a(c: char) -> bool {
  cls::in_upper_set(c) && !cls::is_han(c)
}

#[inline]
fn in_b(c: char) -> bool {
  cls::in_lower_set(c) && !cls::is_han(c)
}

pub(crate) fn next_piece<U: Unit>(units: &[U], pos: usize) -> usize {
  let (c0, l0) = U::decode(units, pos);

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
mod tests {
  use super::*;

  fn scan_pieces<U: Unit>(units: &[U]) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < units.len() {
      let end = next_piece(units, pos);
      assert!(
        end > pos && end <= units.len(),
        "bad piece end {end} at {pos}"
      );
      let mut s = String::new();
      let mut i = pos;
      while i < end {
        let (c, l) = U::decode(units, i);
        s.push(c);
        i += l;
      }
      out.push(s);
      pos = end;
    }
    out
  }

  static ORACLE: std::sync::LazyLock<crate::utok::pretoken::Splitter> =
    std::sync::LazyLock::new(|| {
      crate::utok::pretoken::Splitter::new(&[crate::utok::tables::KIMI_K2_PATTERN])
    });

  fn regex_pieces(text: &str) -> Vec<String> {
    ORACLE.split(text).into_iter().map(str::to_owned).collect()
  }

  fn check(text: &str) {
    let want = regex_pieces(text);
    assert_eq!(
      scan_pieces(text.as_bytes()),
      want,
      "u8 split drift on {text:?}"
    );
    let u16s: Vec<u16> = text.encode_utf16().collect();
    assert_eq!(
      scan_pieces(u16s.as_slice()),
      want,
      "u16 split drift on {text:?}"
    );
    let u32s: Vec<u32> = text.chars().map(|c| c as u32).collect();
    assert_eq!(
      scan_pieces(u32s.as_slice()),
      want,
      "u32 split drift on {text:?}"
    );
  }

  #[test]
  fn kimi_scanner_matches_regex_on_fixtures() {
    let raw = include_str!("../../../fixtures/kimi_k2.json");
    let v: serde_json::Value = serde_json::from_str(raw).unwrap();
    for case in v["cases"].as_array().unwrap() {
      check(case["text"].as_str().unwrap());
    }
  }

  #[test]
  fn kimi_scanner_matches_regex_on_edges() {
    for text in [
      "",
      "'",
      "''",
      "'s",
      "x'S y'RE z'Ll w'ſ q'ſt",
      "can't CAN'T Can'T can'tt",
      "HELLO Hello hELLO ǅungla ǄUNGLA",
      "a\u{301}\u{301}ABC \u{301}abc \u{301}\u{301}",
      "〇々中文 一二三456 ７８９",
      "中文English中文 中文english ENGLISH中文",
      "!HELLO !hello ¡Hola! ¿qué?",
      " !! !?\r\n\n x",
      "  \t\r\n \n\t  ",
      "\r \n \r\n\r\n\t",
      "a  b   c    ",
      " 12 345 6789 12345",
      "👍🏽x 👨‍👩‍👧‍👦 𝕏≈∑ 𠀀𠀁a𠀂",
      "ᵃᵇᶜ modifier ʰʷ letters",
      "ǰŠŽ æÆœŒ ß ẞ",
    ] {
      check(text);
    }
  }

  #[test]
  fn kimi_scanner_matches_regex_on_random_text() {
    let pool: Vec<char> = concat!(
      "abcdefgh XYZ ǅǄǆ 中文漢字词语〇々 ",
      "0123456789٠١٢٣๓๔ ７８",
      "'stremvld ſ ",
      "!?#$%&*()-_=+[]{};:,.<>/\\|\"`~@^",
      " \t\r\n\u{a0}\u{2028}\u{3000}",
      "\u{301}\u{308}\u{4dc}\u{5d0}\u{916}\u{c15}\u{1f600}👍🏽𝕏𠀀𐍈",
      "éàüñ ΑΒΓαβγ АБВабв 가나다 カナかな",
    )
    .chars()
    .collect();
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut rand = move || {
      state ^= state << 13;
      state ^= state >> 7;
      state ^= state << 17;
      state
    };
    for _ in 0..2000 {
      let len = (rand() % 64) as usize;
      let text: String = (0..len)
        .map(|_| pool[(rand() as usize) % pool.len()])
        .collect();
      check(&text);
    }
  }
}
