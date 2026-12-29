use super::*;

fn request(text: &str, prefix: &str, suffix: &str, part: SelectPart) -> TextSelectRequest {
  TextSelectRequest {
    text: text.to_owned(),
    prefix: prefix.to_owned(),
    suffix: suffix.to_owned(),
    part,
  }
}

fn range(start: usize, length: usize) -> Utf16Range {
  Utf16Range { start, length }
}

#[test]
fn offsets_count_utf16_units() {
  let value = "😀 café 😀 tea";
  let tea = request("tea", "", "", SelectPart::Text).locate(value);
  assert_eq!(tea, Ok(range(11, 3)));
  assert_eq!(utf16_slice(value, range(11, 3)), Some("tea"));
  assert_eq!(
    request("😀", "café ", "", SelectPart::End).locate(value),
    Ok(range(10, 0))
  );
  assert_eq!(utf16_slice("a😀b", range(2, 1)), None);
}

#[test]
fn repeated_text_is_ambiguous_until_context_picks_one() {
  let value = "red cat, blue cat, red cat";
  assert_eq!(
    request("cat", "", "", SelectPart::Text).locate(value),
    Err(TextRangeError::Ambiguous {
      text: "cat".to_owned(),
      matched: 3,
      context: Context {
        prefix: String::new(),
        suffix: String::new()
      },
      offsets: vec![4, 14, 23],
    })
  );
  assert_eq!(
    request("cat", "blue ", "", SelectPart::Text).locate(value),
    Ok(range(14, 3))
  );
}
