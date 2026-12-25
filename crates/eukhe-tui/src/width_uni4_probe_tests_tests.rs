use super::*;

#[test]
fn ts_reference_widths() {
  // Values captured from the TS binary's visibleWidth (dist/utils.js).
  assert_eq!(str_width("\u{93E}"), 0); // Mc mark: TS \p{Mark} zero cluster
  assert_eq!(str_width("\u{93E}\u{200D}"), 0);
  assert_eq!(str_width("\u{0600}1"), 1); // prepend mark merges forward
  assert_eq!(str_width("\u{0600}"), 0); // trailing prepend mark: base eaten
  assert_eq!(str_width("#\u{FE0F}\u{20E3}"), 2);
  assert_eq!(str_width(":\u{FE0F}"), 1); // VS16 on a non-emoji base
  assert_eq!(str_width("\u{2B50}"), 2); // single-codepoint RGI (EAW N)
  assert_eq!(str_width("\u{2122}\u{FE0F}"), 2); // TM + VS16 is RGI
  assert_eq!(str_width("\u{2122}"), 1);
  assert_eq!(str_width("\u{2610}\u{FE0F}"), 1); // ballot box: not emoji
  assert_eq!(str_width("\u{1F004}"), 2);
  assert_eq!(str_width("\u{231A}"), 2);
  assert_eq!(str_width("\u{00A1}"), 1); // ambiguous
  assert_eq!(str_width("\u{20000}"), 2);
  assert_eq!(str_width("ก\u{0E48}"), 1); // Thai mai ek cluster
  assert_eq!(str_width("กำ"), 2); // SARA AM is a trailing spacing mark
  assert_eq!(str_width("ກ\u{0EB3}"), 2);
  assert_eq!(str_width("a\tb"), 5); // tab measures like TS's 3-space swap
  assert_eq!(str_width("\u{FEFF}"), 0);
  assert_eq!(str_width("a\u{200d}b"), 2);
  assert_eq!(str_width("\u{115f}"), 0);
  assert_eq!(str_width("\u{115f}\u{1161}"), 1);
  assert_eq!(str_width("\u{1161}"), 1);
  assert_eq!(str_width("\u{d7b0}"), 1);
  assert_eq!(str_width("\u{1100}\u{1161}\u{11a8}"), 2); // one LVT cluster, base W
}
