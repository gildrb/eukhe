use reqwest::header::HeaderMap;

use eukhe_types::pi_ai::{IndexMap, ProviderHeaders};

/// Auth is supplied by any accepted, nonblank header, even among case aliases.
pub(crate) fn has_nonblank_header(headers: Option<&ProviderHeaders>, names: &[&str]) -> bool {
  headers.is_some_and(|headers| {
    headers.iter().any(|(key, value)| {
      names.iter().any(|name| key.eq_ignore_ascii_case(name))
        && value
          .as_deref()
          .is_some_and(|value| !super::js::js_trim(value).is_empty())
    })
  })
}

/// Fetch's isomorphic decode of a header value: each byte is one code point.
fn isomorphic_decode(bytes: &[u8]) -> String {
  bytes.iter().copied().map(char::from).collect()
}

/// Join all values for `name`, decoding each byte as one code point.
pub(super) fn joined_header(headers: &HeaderMap, name: &str) -> Option<String> {
  let mut values = headers.get_all(name).iter();
  let first = values.next()?;
  let mut joined = isomorphic_decode(first.as_bytes());
  for value in values {
    joined.push_str(", ");
    joined.extend(value.as_bytes().iter().copied().map(char::from));
  }
  Some(joined)
}

/// TS `headersToRecord(headers)`: the `Headers.entries()` view of a response's
/// headers. Names are lowercase and sorted; repeated values join with `", "`,
/// except `set-cookie`, whose entries stay separate (so the last one wins).
#[must_use]
pub fn headers_to_record(headers: &HeaderMap) -> IndexMap<String, String> {
  let mut names: Vec<&str> = headers
    .keys()
    .map(reqwest::header::HeaderName::as_str)
    .collect();
  names.sort_unstable();
  let mut record = IndexMap::with_capacity(names.len());
  for name in names {
    let value = if name == "set-cookie" {
      headers
        .get_all(name)
        .iter()
        .next_back()
        .map_or_default(|value| isomorphic_decode(value.as_bytes()))
    } else {
      joined_header(headers, name).unwrap_or_default()
    };
    record.insert(name.to_owned(), value);
  }
  record
}

/// TS `providerHeadersToRecord(...headerSources)`: merge header sources in
/// order, case-insensitively; a later source overrides an earlier one (keeping
/// its own spelling and moving to the end), and a `None` value removes the
/// header. `None` when nothing remains.
#[must_use]
pub fn provider_headers_to_record(
  sources: &[Option<&ProviderHeaders>],
) -> Option<IndexMap<String, String>> {
  let mut merged: IndexMap<String, (String, String)> = IndexMap::new();
  for source in sources.iter().flatten() {
    for (name, value) in *source {
      let normalized = name.to_lowercase();
      merged.shift_remove(&normalized);
      if let Some(value) = value {
        merged.insert(normalized, (name.clone(), value.clone()));
      }
    }
  }
  (!merged.is_empty()).then(|| merged.into_values().collect())
}

#[cfg(test)]
#[path = "headers_tests.rs"]
mod tests;
