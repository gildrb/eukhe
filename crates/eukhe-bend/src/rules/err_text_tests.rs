use super::*;

/// The verdicts come from the compiled core: a phrase in any case, a
/// status code only as a whole word, a gap char that is no line
/// terminator, a Kelvin sign for the k.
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
