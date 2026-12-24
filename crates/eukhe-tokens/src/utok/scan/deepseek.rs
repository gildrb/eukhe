use super::{cls, digits_end, newline, punct_end, run_end, word_end, ws_end};
use crate::utok::utf::Unit;

pub(crate) fn for_each_piece<U: Unit>(units: &[U], f: &mut impl FnMut(&[U])) {
  isolated(units, digits_end, &mut |p1: &[U]| {
    isolated(p1, cjk_end, &mut |p2: &[U]| {
      isolated(p2, main_end, f);
    });
  });
}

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

#[inline]
const fn is_cjk(c: char) -> bool {
  matches!(c as u32, 0x3040..=0x30FF | 0x4E00..=0x9FA5)
}

fn cjk_end<U: Unit>(units: &[U], pos: usize) -> Option<usize> {
  let i = run_end(units, pos, is_cjk);
  (i > pos).then_some(i)
}

fn main_end<U: Unit>(units: &[U], pos: usize) -> Option<usize> {
  let (c, n) = U::decode(units, pos);

  if c.is_ascii_punctuation() {
    let i = run_end(units, pos + n, |c| c.is_ascii_alphabetic());
    if i > pos + n {
      return Some(i);
    }
  }

  word_end(units, pos, cls::letter_or_mark, cls::is_punct_symbol)
    .or_else(|| punct_end(units, pos, cls::is_punct_symbol, newline))
    .or_else(|| ws_end(units, pos))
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
    for_each_piece(units, &mut |p: &[U]| {
      assert!(!p.is_empty(), "empty piece");
      let mut s = String::new();
      let mut i = 0;
      while i < p.len() {
        let (c, l) = U::decode(p, i);
        s.push(c);
        i += l;
      }
      out.push(s);
    });
    out
  }

  static ORACLE: std::sync::LazyLock<crate::utok::pretoken::Splitter> =
    std::sync::LazyLock::new(|| {
      crate::utok::pretoken::Splitter::new(&[
        crate::utok::tables::DEEPSEEK_STAGE_DIGITS,
        crate::utok::tables::DEEPSEEK_STAGE_CJK,
        crate::utok::tables::DEEPSEEK_STAGE_MAIN,
      ])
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
  fn deepseek_scanner_matches_regex_on_fixtures() {
    let raw = include_str!("../../../fixtures/deepseek3.json");
    let v: serde_json::Value = serde_json::from_str(raw).unwrap();
    for case in v["cases"].as_array().unwrap() {
      check(case["text"].as_str().unwrap());
    }
  }

  #[test]
  fn deepseek_scanner_matches_regex_on_edges() {
    for text in [
      "",
      ".NET (foo) #include <stdio.h> C++ -O2",
      ".net .NET. ..NET .1 a.b.c",
      "1234 12345 123456789 ٣٤٥٦ ７８９０",
      "第123章abc一二三def゠ー・ヿ぀ゟ",
      "一2三45六789零",
      "中文English日本語한국어",
      "々〇〆 hancount",
      "a\u{301}bc \u{301}abc \u{301}\u{301} x\u{300}",
      " word  two   ",
      " !! ?x !x ¡Hola! ¿qué?",
      "$100 €50 √2 ≈π",
      "\r\n \n\r \t\r\n\t",
      "foo\r\nbar!\r\n\r\n",
      "(((x))) [a](b){c}",
      "👍🏽x 👨‍👩‍👧‍👦 𝕏≈∑ 𠀀𠀁a𠀂",
      "\u{200b}word \u{a0}x \u{3000}中",
      "can't won't it's",
      "+\u{10953}上 a\u{10953}b \u{10953}\u{10953}",
    ] {
      check(text);
    }
  }

  #[test]
  fn deepseek_scanner_matches_regex_on_random_text() {
    let pool: Vec<char> = concat!(
      "abcdefgh XYZ Net include ",
      "0123456789٠١٢٣๓๔７８",
      "中文漢字一龥぀ゟ゠ヿー・々〇",
      "가나다 カナかな éàüñ ΑΒΓαβγ АБВ עבר ",
      "!?#$%&*()-_=+[]{};:,.<>/\\|\"`~@^'",
      " \t\r\n\u{a0}\u{2028}\u{3000}\u{200b}",
      "\u{301}\u{308}\u{5d0}\u{916}\u{1f600}👍🏽𝕏𠀀𐍈€√≈\u{10953}",
    )
    .chars()
    .collect();
    for seed in [
      0xdee9_5eec_0000_0000u64,
      0x9e37_79b9_7f4a_7c15,
      0x0dd0_c0de_5eed_0001,
      0xfeed_face_cafe_beef,
    ] {
      let mut state = seed;
      let mut rand = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
      };
      for _ in 0..800 {
        let len = (rand() % 64) as usize;
        let text: String = (0..len)
          .map(|_| pool[(rand() as usize) % pool.len()])
          .collect();
        check(&text);
      }
    }
  }
}
