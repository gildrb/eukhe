//! The HTTP `retry-after` parsing family: the header lookup, the
//! seconds-vs-HTTP-date forms, and the civil-date math behind the date form.
use super::now_ms;
use crate::utils::provider_retry::HttpDate;

pub(super) fn header_value<'a, S: std::hash::BuildHasher>(
    headers: &'a std::collections::HashMap<String, String, S>,
    name: &str,
) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// A lenient numeric retry header (finite, non-negative) as a u64 wait in
/// milliseconds. `scale` converts the header's unit to milliseconds: 1 for
/// `retry-after-ms` (already milliseconds), 1000 for the seconds of
/// `retry-after`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn lenient_wait_ms(value: &str, scale: f64) -> Option<u64> {
    let parsed = value.parse::<f64>().ok()?;
    if parsed.is_finite() && parsed >= 0.0 {
        Some((parsed * scale) as u64)
    } else {
        None
    }
}

/// Parse Retry-After / Retry-After-Ms headers into a millisecond wait.
#[must_use]
pub fn parse_retry_after_ms<S: std::hash::BuildHasher>(
    headers: &std::collections::HashMap<String, String, S>,
) -> Option<u64> {
    if let Some(ms) =
        header_value(headers, "retry-after-ms").and_then(|value| lenient_wait_ms(value, 1.0))
    {
        return Some(ms);
    }
    let raw = header_value(headers, "retry-after")?;
    if let Some(ms) = lenient_wait_ms(raw, 1000.0) {
        return Some(ms);
    }
    // HTTP-date form: compute the delta against now.
    let date_ms = HttpDate::stream_header(raw)?.prefix_millis()?;
    Some(u64::try_from(date_ms).unwrap_or(0).saturating_sub(now_ms()))
}
