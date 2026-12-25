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
