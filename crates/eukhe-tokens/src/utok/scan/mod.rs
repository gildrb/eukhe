//! Hand-written per-family codepoint scanners (runtime pre-tokenization).
//!
//! Contract (see `pretoken`): each family exposes
//! `pub fn next_piece<U: Unit>(units: &[U], pos: usize) -> usize` returning
//! the END unit offset of the piece starting at `pos` (`pos < end <= len`).
//! Scanners run natively over any UTF flavor via [`Unit::decode`] — no
//! regex engine, no transcode. Correctness bar: piece boundaries identical
//! to the family's reference regex under fancy-regex/`regex`-module
//! semantics (leftmost-first alternation, greedy with backtracking);
//! fancy-regex remains a dev/test-only differential reference.
//!
//! Shared pieces: [`cls`] holds the character classes the patterns use,
//! and the helpers below implement whole alternates that recur across
//! families (contraction suffix, digit runs, punctuation runs, the
//! whitespace trio).

pub(crate) mod cl100k;
pub(crate) mod deepseek;
pub(crate) mod kimi;
pub(crate) mod o200k;
pub(crate) mod qwen;

use crate::utok::utf::Unit;

/// Shared character classes. `\s` in the reference regexes is exactly the
/// Unicode `White_Space` property, i.e. [`char::is_whitespace`];
/// `\p{L}`/`\p{N}`/`\p{M}` are the general-category groups.
///
/// **UCD generation.** [`crate::utok::ucd`] resolves General Category and
/// Script against UCD 16.0.0 tables to match the reference regex engines
/// (fancy-regex, tiktoken-rs), so lookups call it directly.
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

    /// `[\p{P}\p{S}]` — the reference regex class of `DeepSeek`'s
    /// punctuation/symbol alternates. Via [`group`], so the 17.0
    /// symbol/punctuation additions stay outside the class like the
    /// reference engine sees them.
    #[inline]
    pub(crate) fn is_punct_symbol(c: char) -> bool {
        matches!(group(c), GCG::Punctuation | GCG::Symbol)
    }

    #[inline]
    pub(crate) const fn is_ws(c: char) -> bool {
        c.is_whitespace()
    }

    /// `\p{Han}` = Script=Han (includes e.g. 〇 U+3007 Nl and 々 U+3005 Lm).
    /// The 17.0 additions include 4321 Han scalars (CJK ext. J, the ext.
    /// B/F tail fills, and U+16FF2..=U+16FF6) that are `Script=Unknown` for
    /// the reference engine.
    #[inline]
    pub(crate) fn is_han(c: char) -> bool {
        !c.is_ascii() && c.script() == Script::Han
    }
    /// `[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}]` — tiktoken's "uppercase or
    /// caseless letter" set. Overlaps [`in_lower_set`] on `Lm`/`Lo`/`M`.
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

    /// `[\p{Ll}\p{Lm}\p{Lo}\p{M}]` — "lowercase or caseless letter" set.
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

/// Decode the codepoint at `i`, or `None` at end of input.
#[inline]
pub(crate) fn decode_at<U: Unit>(units: &[U], i: usize) -> Option<(char, usize)> {
    (i < units.len()).then(|| U::decode(units, i))
}

/// `(?i:'s|'t|'re|'ve|'m|'ll|'d)` at `pos`. Returns the end, or `pos` when
/// absent (the alternate is used both standalone and as an optional
/// suffix). Case-insensitivity is simple case folding, so `'s` also
/// matches U+017F ſ — matching the reference regex engines.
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

/// `\p{N}{1,3}` at `pos`.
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

/// End of the maximal run satisfying `accept`, possibly empty.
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

/// Optional non-newline prefix followed by a nonempty run. When a mark
/// belongs to both classes, treating it as part of the run also covers
/// the greedy prefix backtracking on a lone mark.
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

/// `prefix? upper* lower+ | prefix? upper+ lower*` plus an optional
/// contraction. Kimi excludes Han from both case sets. Marks are the only
/// possible prefix also in the body; including one in the upper run gives
/// the same end and keeps it available for backtracking.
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
    // Greedy lower+ wins. Otherwise upper* gives back through the last
    // shared Lm/Lo/M, or the second alternate takes the upper run alone.
    let lower_end = run_end(units, upper_end, lower);
    let end = if lower_end > upper_end {
        lower_end
    } else {
        last_shared_end.unwrap_or(upper_end)
    };
    (end > start).then(|| contraction_end(units, end))
}

/// Optional space, a nonempty punctuation run, then the family tail.
/// The body excludes whitespace, so a failed run cannot backtrack.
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

/// A carriage return or line feed. The scanners' `\r`/`\n` class: the
/// newline runs of the word prefixes and the tail of the whitespace and
/// punctuation alternates (`\r` appears in every reference pattern beside
/// `\n`).
#[inline]
pub(crate) const fn newline(c: char) -> bool {
    matches!(c, '\r' | '\n')
}

/// The shared final alternates of cl100k, o200k and Kimi. Only o200k
/// includes a slash in the punctuation tail.
#[inline]
fn non_word_end<U: Unit>(units: &[U], pos: usize, tail: impl Fn(char) -> bool) -> usize {
    digits_end(units, pos)
        .or_else(|| punct_end(units, pos, cls::punctuation, tail))
        .or_else(|| ws_end(units, pos))
        // Isolate one codepoint on a gap so the scanner always advances.
        .unwrap_or_else(|| pos + U::decode(units, pos).1)
}

/// The tiktoken whitespace trio `\s*[\r\n]+|\s+(?!\S)|\s+`, in that
/// alternation order, at `pos`:
/// - a run containing a newline matches through its *last* `\r`/`\n` (trailing
///   non-newline whitespace excluded — backtracked `\s*`),
/// - otherwise a run at end of input matches whole,
/// - otherwise the run gives back one codepoint for the `(?!\S)` lookahead
///   (unless it is a single codepoint, which `\s+` takes whole).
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

    /// The General Category and Script tables must resolve against UCD
    /// 16.0.0 so the scanners match the regex-syntax tables.
    #[test]
    fn class_pin_tracks_ucd_generation() {
        assert_eq!(
            UCD_VERSION,
            [(16, 0, 0), (16, 0, 0)],
            "UCD generation moved: GC and Script must resolve against UCD 16.0.0"
        );
    }

    /// Every scalar the class matches, per the reference regex engine (the
    /// `regex`/fancy-regex `regex-syntax` tables the differential oracles
    /// resolve `\p{…}` through).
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

    /// A reference `\p{…}` pattern paired with the [`cls`] predicate that
    /// must reproduce it.
    type Class = (&'static str, fn(char) -> bool);

    /// Exhaustive scalar sweep: each [`cls`] predicate must agree with its
    /// reference-regex class on all 0x110000 codepoints. This is what the
    /// per-family differential tests sample, so it fails first — and it is
    /// the guard against the class tables' UCD generation drifting ahead of
    /// the engine's (unpinned, the 4803 scalars UCD 17.0.0 added over 16.0.0
    /// re-split text and change token ids).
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
