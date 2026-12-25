/// The longest body excerpt an error carries (characters).
const MAX_SNIPPET_CHARS: usize = 300;

/// The response body as one bounded line: whitespace runs collapse to a
/// single space, the text is cut at [`MAX_SNIPPET_CHARS`] with a `...`
/// marker, and an empty body reads `(empty body)`.
#[must_use]
pub fn response_snippet(body: &str) -> String {
  let mut words = body.split_whitespace();
  let Some(first) = words.next() else {
    return "(empty body)".to_string();
  };
  let mut line = first.to_string();
  for word in words {
    line.push(' ');
    line.push_str(word);
  }
  if let Some((cut, _)) = line.char_indices().nth(MAX_SNIPPET_CHARS) {
    format!("{}...", &line[..cut])
  } else {
    line
  }
}

#[cfg(test)]
#[path = "failure_text_tests.rs"]
mod tests;
