use super::{utf16_len, utf16_prefix, utf16_skip, utf16_slice, utf16_suffix};

#[test]
fn counts_and_slices_code_units() {
  let text = "a😀b";
  assert_eq!(utf16_len(text), 4);
  assert_eq!(utf16_prefix(text, 1), "a");
  assert_eq!(utf16_prefix(text, 2), "a");
  assert_eq!(utf16_prefix(text, 3), "a😀");
  assert_eq!(utf16_skip(text, 1), "😀b");
  assert_eq!(utf16_skip(text, 2), "b");
  assert_eq!(utf16_skip(text, 9), "");
  assert_eq!(utf16_suffix(text, 1), "b");
  assert_eq!(utf16_suffix(text, 2), "b");
  assert_eq!(utf16_suffix(text, 3), "😀b");
  assert_eq!(utf16_slice(text, 1, 3), "😀");
  assert_eq!(utf16_slice(text, 2, 3), "");
}
