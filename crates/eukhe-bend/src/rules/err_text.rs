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
mod tests {
  use super::*;

  #[test]
  fn the_core_reads_the_error_text() {
    assert_eq!(
      [
        holds(Rule::Limit, &["x", "Quota exceeded"]),
        holds(
          Rule::Limit,
          &["Server requested 120s retry delay (max: 60s)"]
        ),
        holds(Rule::Transient, &["status 429"]),
        holds(Rule::Transient, &["limit 5242880 bytes"]),
        holds(Rule::Transient, &["soc\u{212a}et hang up"]),
        holds(Rule::CodexRetryable, &["Rate-Limit"]),
        holds(Rule::CodexRetryable, &["rate\u{2028}limit"]),
        holds(Rule::CodexUsageCode, &["USAGE_NOT_INCLUDED"]),
        holds(Rule::CodexTerminal, &["billing"]),
        holds(Rule::Timeout, &["request TimedOut"]),
        holds(Rule::Timeout, &[]),
      ],
      [true, true, true, false, true, true, false, true, true, true, false]
    );
  }
}
