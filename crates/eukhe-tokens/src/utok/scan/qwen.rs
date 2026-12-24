use super::{cls, contraction_end, newline, punct_end, word_end, ws_end};
use crate::utok::utf::Unit;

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
mod tests {

  use crate::utok::tests::support::random_strings;
  use crate::utok::{pretoken::Splitter, tables::QWEN3_PATTERN};

  const TRICKY: &[&str] = &[
    "\u{301}",
    "\u{301}abc",
    "a\u{301}\u{301}b",
    "\u{301}\u{301}",
    "!\u{301}x .\u{301}",
    " \u{301}x",
    "१٣４56 ½Ⅻ①",
    "'ſ 'S it'\u{17f}",
    "'Re'VE'lL'd 'r 'v",
    "。汉字，测试！",
    "x \r\n \n y",
    "a\r\nb\rc\nd",
    "  \n\t\n  end",
    "tail  ",
    " x  5 ",
    "€100 $5.99",
    "a/b//\n/",
    "\r",
    "\n \n",
    "  ",
  ];

  #[test]
  fn qwen_scanner_matches_regex() {
    let reference = Splitter::new(&[QWEN3_PATTERN]);
    let scanner = Splitter::Qwen;
    let corpus: Vec<String> =
      serde_json::from_str(include_str!("../../../fixtures/corpus.json")).unwrap();
    let texts: Vec<String> = corpus
      .into_iter()
      .chain(TRICKY.iter().map(ToString::to_string))
      .chain(random_strings(0x9e60_03e6, 400))
      .collect();
    for text in &texts {
      assert_eq!(
        scanner.split(text),
        reference.split(text),
        "piece boundaries diverge on {text:?}"
      );
    }
  }
}
