//! Qwen3 (3.5/3.6/3.8) split pattern as a codepoint scanner.
//!
//! Reference (qwen3.8.tokenizer.json `pre_tokenizer`, = families.json qwen3):
//! ```text
//! (?i:'s|'t|'re|'ve|'m|'ll|'d)
//! |[^\r\n\p{L}\p{N}]?[\p{L}\p{M}]+
//! |\p{N}
//! | ?[^\s\p{L}\p{M}\p{N}]+[\r\n]*
//! |\s*[\r\n]+
//! |\s+(?!\S)
//! |\s+
//! ```
//! Deviations from cl100k: letter runs include marks (`[\p{L}\p{M}]+`)
//! and the optional prefix class admits marks (real backtracking: a lone
//! mark is both prefix- and run-eligible), `\p{N}` is a SINGLE codepoint
//! (not `{1,3}`), and punctuation runs exclude marks.
//!
//! NFC is not this layer's concern: the engine normalizes before scanning
//! (`BpeEncoding` nfc funnel).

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
mod tests {
    //! Differential: scanner piece boundaries vs the reference fancy-regex
    //! splitter, over corpus + torture cases + seeded random strings.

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
}
