#[must_use]
pub fn utf16_len(text: &str) -> usize {
  text.chars().map(char::len_utf16).sum()
}

#[must_use]
pub fn utf16_ceil_byte_offset(text: &str, units: usize) -> usize {
  let mut counted = 0;
  for (offset, character) in text.char_indices() {
    if counted >= units {
      return offset;
    }
    counted += character.len_utf16();
  }
  text.len()
}

#[must_use]
pub fn utf16_floor_byte_offset(text: &str, units: usize) -> usize {
  let mut counted = 0;
  for (offset, character) in text.char_indices() {
    let next = counted + character.len_utf16();
    if next > units {
      return offset;
    }
    counted = next;
  }
  text.len()
}

#[must_use]
pub fn utf16_prefix(text: &str, units: usize) -> &str {
  &text[..utf16_floor_byte_offset(text, units)]
}

#[must_use]
pub fn utf16_skip(text: &str, units: usize) -> &str {
  &text[utf16_ceil_byte_offset(text, units)..]
}

#[must_use]
pub fn utf16_suffix(text: &str, units: usize) -> &str {
  let mut remaining = units;

  for (index, character) in text.char_indices().rev() {
    let character_units = character.len_utf16();
    if character_units > remaining {
      return &text[index + character.len_utf8()..];
    }
    remaining -= character_units;
  }

  text
}

#[must_use]
pub fn utf16_slice(text: &str, start: usize, end: usize) -> &str {
  let from = utf16_ceil_byte_offset(text, start);
  let to = utf16_floor_byte_offset(text, end);
  if from >= to {
    ""
  } else {
    &text[from..to]
  }
}

pub(crate) fn utf16_units(text: &str) -> Vec<u16> {
  text.encode_utf16().collect()
}

#[cfg(test)]
mod tests {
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
}
