use super::{
  ASCII_CLASS, Class, Side, classify, classify_nonascii, digit_border, digit_border_general,
  hard_kind, hard_kind_general, is_digit_run, is_digit_run_general, is_separator,
  is_separator_general, is_stray_mark, is_stray_mark_general, marks_like_punct,
  marks_like_punct_general, takes_border,
};

/// Every ASCII shortcut has to answer exactly what the Unicode-table path
/// answers. These decide run splitting and boundary markers, so one wrong
/// answer silently changes counts for the most common input there is —
/// and the shortcuts are justified by claims about Unicode data
/// (no ASCII codepoint combines, ASCII has no gc=No/gc=Cf, …) that only an
/// exhaustive comparison can hold to account.
#[test]
fn ascii_fast_paths_match_general() {
  for i in 0u8..128 {
    let c = char::from(i);
    let at = format!("ascii {i:#04x}");
    assert_eq!(ASCII_CLASS[i as usize], classify_nonascii(c), "class {at}");
    assert_eq!(is_separator(c), is_separator_general(c), "separator {at}");
    assert_eq!(
      is_stray_mark(c),
      is_stray_mark_general(c),
      "stray mark {at}"
    );
    assert_eq!(
      digit_border(c),
      digit_border_general(c),
      "digit border {at}"
    );
    assert_eq!(
      marks_like_punct(c),
      marks_like_punct_general(c),
      "punct-like {at}"
    );
    let body = c.to_string();
    assert_eq!(
      is_digit_run(&body),
      is_digit_run_general(&body),
      "digit run {at}"
    );
  }
  // The ASCII digit-run shortcut also has to agree on runs, not just on
  // single characters: uniform, mixed, and empty.
  for body in [
    "",
    "0",
    "12",
    "123456789",
    "1a",
    "a1",
    "1 2",
    "٣",
    "1٣",
    "½",
    "12½",
  ] {
    assert_eq!(
      is_digit_run(body),
      is_digit_run_general(body),
      "digit run {body:?}"
    );
  }
}

/// `takes_border` is the one place that decides whether a run writes a
/// punct-style marker of its own, so the class shortcuts inside it have
/// to be pinned against the full conditions they stand for. The digit
/// clause is the subtle one: only a *uniform* digit run takes the digit
/// border, so `½` (gc=No) is marked while `½中` (a mixed No/Hard run)
/// is not, even though its edge character is `½`.
#[test]
fn takes_border_matches_class_conditions() {
  // Punct always; wordy, stray-mark and space never.
  assert!(takes_border("!", Class::Punct, Side::Left));
  assert!(takes_border("!", Class::Punct, Side::Right));
  assert!(!takes_border("a", Class::Wordy, Side::Left));
  assert!(!takes_border("a", Class::Wordy, Side::Right));
  assert!(!takes_border("\u{0301}", Class::StrayMark, Side::Left));
  assert!(!takes_border(" ", Class::Space, Side::Right));
  // Uniform digit runs take the digit border on both sides.
  assert!(takes_border("½", Class::Hard, Side::Left));
  assert!(takes_border("½", Class::Hard, Side::Right));
  assert!(takes_border("٣", Class::Digit, Side::Left));
  assert!(!takes_border("½中", Class::Hard, Side::Left));
  assert!(!takes_border("½中", Class::Hard, Side::Right));
  assert!(takes_border("—", Class::Hard, Side::Left));
  assert!(takes_border("\u{fe0f}", Class::Hard, Side::Right));
  assert!(!takes_border("。", Class::Hard, Side::Left));
  assert!(!takes_border("中", Class::Hard, Side::Right));
}

/// PUNCT is the class `marks_like_punct` mirrors on ASCII; if that ever
/// stops holding, the shortcut above is reading the wrong table.
#[test]
fn ascii_punct_class_is_punct_like() {
  for i in 0u8..128 {
    let c = char::from(i);
    assert_eq!(
      ASCII_CLASS[i as usize] == Class::Punct,
      marks_like_punct_general(c),
      "ascii {i:#04x}"
    );
  }
}

/// The ideograph shortcut answers for ~38 k codepoints without a Unicode
/// lookup; if any of them is not gc=Lo in the vendored tables (an
/// unassigned hole, a future reassignment), the shortcut would silently
/// mark borders differently, so every codepoint in the ranges is compared.
#[test]
fn ideograph_shortcut_matches_general() {
  let ranges = [0x3400u32..=0x4dbf, 0x4e00..=0x9fff, 0xac00..=0xd7a3];
  let mut checked = 0usize;
  for cp in ranges.into_iter().flatten() {
    let c = char::from_u32(cp).expect("ideograph ranges hold no surrogate");
    assert_eq!(classify(c), classify_nonascii(c), "class {cp:#06x}");
    assert_eq!(
      marks_like_punct(c),
      marks_like_punct_general(c),
      "punct-like {cp:#06x}"
    );
    assert_eq!(hard_kind(c), hard_kind_general(c), "hard kind {cp:#06x}");
    checked += 1;
  }
  assert_eq!(
    checked,
    0x4dbf - 0x3400 + 0x9fff - 0x4e00 + 0xd7a3 - 0xac00 + 3
  );
}
