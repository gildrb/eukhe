//! The HTTP `retry-after` parsing family: the header lookup, the
//! seconds-vs-HTTP-date forms, and the civil-date math behind the date form.
use super::now_ms;
use crate::utils::js::days_from_civil;

pub(super) fn header_value<S: std::hash::BuildHasher>(
    headers: &std::collections::HashMap<String, String, S>,
    name: &str,
) -> Option<String> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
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
    if let Some(value) = header_value(headers, "retry-after-ms") {
        if let Some(ms) = lenient_wait_ms(&value, 1.0) {
            return Some(ms);
        }
    }
    let raw = header_value(headers, "retry-after")?;
    if let Some(ms) = lenient_wait_ms(&raw, 1000.0) {
        return Some(ms);
    }
    // HTTP-date form: compute the delta against now.
    let date_ms = parse_http_date(&raw)?;
    // Epoch millis fit i64; the max(0) floor keeps the delta non-negative for the u64 wait.
    #[allow(clippy::cast_possible_wrap)]
    let now = now_ms() as i64;
    #[allow(clippy::cast_sign_loss)]
    let wait = (date_ms - now).max(0) as u64;
    Some(wait)
}

fn parse_http_date(raw: &str) -> Option<i64> {
    // Minimal IMF-fixdate parser: "Sun, 06 Nov 1994 08:49:37 GMT".
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() < 6 {
        return None;
    }
    let day: i64 = parts[1].parse().ok()?;
    let month = match parts[2].to_ascii_lowercase().as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" => 10,
        "nov" => 11,
        "dec" => 12,
        _ => return None,
    };
    let year: i64 = parts[3].parse().ok()?;
    let time: Vec<&str> = parts[4].split(':').collect();
    if time.len() < 3 {
        return None;
    }
    let (h, m, s): (i64, i64, i64) = (
        time[0].parse().ok()?,
        time[1].parse().ok()?,
        time[2].parse().ok()?,
    );
    let days = days_from_civil(year, month, day);
    Some((days * 86_400 + h * 3600 + m * 60 + s) * 1000)
}
