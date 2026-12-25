use super::*;

#[test]
fn offsets_convert_across_astral_characters() {
  let value = "a😀b";
  let range = Utf16Range {
    start: 1,
    length: 3,
  };
  assert_eq!(char_span(value, range), Some((1, 3)));
  assert_eq!(utf16_span(value, 3, 1), Some(range));
  assert_eq!(
    char_span(
      value,
      Utf16Range {
        start: 2,
        length: 0
      }
    ),
    None
  );
  assert_eq!(utf16_span(value, 0, 4), None);
  assert_eq!(
    char_span(
      value,
      Utf16Range {
        start: 4,
        length: 0
      }
    ),
    Some((3, 3))
  );
}
