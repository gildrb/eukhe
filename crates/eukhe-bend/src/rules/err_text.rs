use crate::wire::Writer;
use crate::Entry;

/// The rules of the entry, each one table of phrases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
  /// A quota, billing or admission limit, or the HTTP layer's refused
  /// server wait: a retry cannot cure it (eukhe-ai `utils/retry.rs`).
  Limit,
  /// A transient provider or transport failure, its status codes and
  /// transport words as whole words (eukhe-ai `utils/retry.rs`).
  Transient,
  /// The Codex client's terminal rate limit of a 429.
  CodexTerminal,
  /// The Codex client's retryable text.
  CodexRetryable,
  /// The Codex client's usage-limit error code.
  CodexUsageCode,
  /// A timeout in the Anthropic client's send error.
  Timeout,
}

impl Rule {
  const fn tag(self) -> u32 {
    self as u32
  }
}

/// Whether `rule` holds for one of `texts`.
#[must_use]
pub fn holds(rule: Rule, texts: &[&str]) -> bool {
  let mut request = Writer::new();
  request.tag(rule.tag()).count(texts.len());
  for text in texts {
    request.prefix(text);
  }
  Entry::ErrText.evaluate(&mut request, crate::wire::read_bool)
}

#[cfg(test)]
#[path = "err_text_tests.rs"]
mod tests;
