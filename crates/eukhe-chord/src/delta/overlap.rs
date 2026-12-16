//! `overlap` of `delta/index.ts`: the longest suffix of one string that is a
//! prefix of another, in UTF-16 code units.

use crate::json::utf16_units;

/// Default head probe length of [`overlap`].
pub const DEFAULT_OVERLAP_PROBE: usize = 64;
/// Default candidate bound of [`overlap`].
pub const DEFAULT_OVERLAP_CANDIDATES: usize = 8;

/// Longest suffix of `a` (within its last `scan` code units) that is a prefix
/// of `b`, in UTF-16 code units, with the default probe (64) and candidate
/// bound (8).
///
/// Always correct: the returned `n` satisfies
/// `a.slice(a.length - n) === b.slice(0, n)`. Gives up (returns 0) on
/// repetitive input with too many candidates.
///
/// ```
/// assert_eq!(eukhe_chord::delta::overlap("abcdefgh", "defghxyz", 65_536), 5);
/// ```
#[must_use]
pub fn overlap(a: &str, b: &str, scan: usize) -> usize {
    overlap_with(
        a,
        b,
        scan,
        DEFAULT_OVERLAP_PROBE,
        DEFAULT_OVERLAP_CANDIDATES,
    )
}

/// [`overlap`] with an explicit head `probe` length and `max_candidates`.
#[must_use]
pub fn overlap_with(a: &str, b: &str, scan: usize, probe: usize, max_candidates: usize) -> usize {
    if a.is_empty() || b.is_empty() || scan == 0 {
        return 0;
    }
    // At most three UTF-8 bytes per UTF-16 unit. Trim by units after decoding:
    // the scan boundary can fall between the two halves of a surrogate pair.
    let start = a.floor_char_boundary(a.len().saturating_sub(scan.saturating_mul(3)));
    let units = utf16_units(&a[start..]);
    let tail = &units[units.len().saturating_sub(scan)..];
    // An overlap never exceeds the tail and the head never exceeds the probe,
    // so only that much of `b` matters; `b.length` is exact when shorter.
    let needed = tail.len().max(probe);
    let b_units: Vec<u16> = b.encode_utf16().take(needed).collect();
    // A long head first (few candidates, catches large overlaps), then one
    // unit, which finds any overlap at the cost of more candidates.
    for head_length in [probe.min(b_units.len()), 1] {
        let head = &b_units[..head_length];
        // A zero-length probe includes the empty suffix as its final candidate.
        let mut candidates = (0..=tail.len())
            .map(|start| &tail[start..])
            .filter(|suffix| suffix.starts_with(head))
            .take(max_candidates);
        if let Some(shared) = candidates.find(|suffix| b_units.starts_with(suffix)) {
            return shared.len();
        }
        if head_length == 1 {
            break;
        }
    }
    0
}
