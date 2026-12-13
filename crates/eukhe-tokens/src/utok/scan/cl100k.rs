//! tiktoken `cl100k_base` split pattern as a codepoint scanner.
//!
//! Reference (tiktoken-rs 0.7.0 / openai/tiktoken `openai_public`):
//! ```text
//! (?i:'s|'t|'re|'ve|'m|'ll|'d)
//! |[^\r\n\p{L}\p{N}]?\p{L}+
//! |\p{N}{1,3}
//! | ?[^\s\p{L}\p{N}]+[\r\n]*
//! |\s*[\r\n]+
//! |\s+(?!\S)
//! |\s+
//! ```
//! Unlike o200k, the contraction is a standalone *leading* alternate
//! (words split as `that` + `'s`) and letter runs are plain `\p{L}+`
//! (marks excluded, no case split).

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
