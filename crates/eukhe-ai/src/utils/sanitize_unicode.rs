use std::borrow::Cow;

#[must_use]
pub fn sanitize_surrogates(text: &str) -> Cow<'_, str> {
  Cow::Borrowed(text)
}

#[must_use]
pub fn sanitize_surrogates_utf16(units: &[u16]) -> String {
  char::decode_utf16(units.iter().copied())
    .filter_map(Result::ok)
    .collect()
}

#[cfg(test)]
#[path = "sanitize_unicode_tests.rs"]
mod tests;
