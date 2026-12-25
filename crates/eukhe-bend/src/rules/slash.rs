use crate::wire::{WireError, Writer};
use crate::Entry;

/// The candidate to suggest for the typed name `typed`, if any.
#[must_use]
pub fn suggestion<'a>(typed: &str, candidates: &[&'a str]) -> Option<&'a str> {
  let mut request = Writer::new();
  request.str(typed).count(candidates.len());
  for candidate in candidates {
    request.str(candidate);
  }
  Entry::SlashSuggest.evaluate(&mut request, |reader| {
    reader.optional(|reader| {
      candidates
        .get(reader.count()?)
        .copied()
        .ok_or(WireError::malformed("the index of a candidate"))
    })
  })
}

#[cfg(test)]
#[path = "slash_tests.rs"]
mod tests;
