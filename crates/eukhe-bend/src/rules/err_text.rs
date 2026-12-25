use crate::wire::Writer;
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
  Limit,
  Transient,
  CodexTerminal,
  CodexRetryable,
  CodexUsageCode,
  Timeout,
}

impl Rule {
  const fn tag(self) -> u32 {
    self as u32
  }
}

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
