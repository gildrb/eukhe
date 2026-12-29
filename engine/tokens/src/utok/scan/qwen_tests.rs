use crate::utok::tests::support::random_strings;
use crate::utok::{pretoken::Splitter, tables::QWEN3_PATTERN};

/// Qwen-torture: mark prefix/run overlap, single-codepoint numbers,
/// mark-free punctuation runs, contraction folds, whitespace trio.
const TRICKY: &[&str] = &[
  "\u{301}",            // lone mark: run via prefix backtrack
  "\u{301}abc",         // mark prefix + letter run (one piece)
  "a\u{301}\u{301}b",   // marks ride the run
  "\u{301}\u{301}",     // mark prefix + mark run
  "!\u{301}x .\u{301}", // prefix vs punct on mark boundary
  " \u{301}x",          // space prefix + mark-led run
  "१٣４56 ½Ⅻ①",         // \p{N} single: Devanagari/Arabic/fullwidth/vulgar/roman
  "'ſ 'S it'\u{17f}",   // long-s contraction fold
  "'Re'VE'lL'd 'r 'v",  // two-letter folds and near-misses
  "。汉字，测试！",     // CJK punct prefix on letter runs
  "x \r\n \n y",        // \s*[\r\n]+ through last newline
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
