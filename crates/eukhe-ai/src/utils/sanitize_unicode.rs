use std::borrow::Cow;

/// TS `sanitizeSurrogates(text)` for a Rust string: valid UTF-8 has no
/// unpaired surrogates, so the text is returned as is.
#[must_use]
pub fn sanitize_surrogates(text: &str) -> Cow<'_, str> {
  Cow::Borrowed(text)
}

/// TS `sanitizeSurrogates(text)` over UTF-16 code units: remove unpaired
/// surrogates and decode the rest.
#[must_use]
pub fn sanitize_surrogates_utf16(units: &[u16]) -> String {
  char::decode_utf16(units.iter().copied())
    .filter_map(Result::ok)
    .collect()
}

#[cfg(test)]
#[path = "sanitize_unicode_tests.rs"]
mod tests;
