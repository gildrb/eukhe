//! Log-line parsing for the incident classifier (TS
//! `parseIncidentLogLine` / `parseIncidentDaemonLogLine` and the
//! `timestampToMs` helper).

use super::rules::{IncidentRules, IncidentShape};
use super::{IncidentLogEntry, LogLevel};

/// `~/.eukhe/logs/agent.jsonl` is written with `Z`-suffixed ISO
/// timestamps (the daemon's `now_iso`); the daemon-log fallback's
/// bracketed timestamps carry the same zone. This parser accepts the
/// `Date.parse` subset the daemon emits: `YYYY-MM-DD` (UTC midnight),
/// optionally followed by `[T ]HH:MM[:SS[.fff...]]` and a zone (`Z` or
/// `±HH:MM` / `±HHMM`). A date-time without a zone parses as UTC — the
/// TS `Date.parse` would read the local zone there, but no daemon log
/// line is ever emitted without one, and the incident window itself is
/// UTC-end-to-end.
#[must_use]
pub fn timestamp_to_ms(ts: &str) -> Option<i64> {
    parse_timestamp(ts.trim(), Source::Log)
}

/// Incident bounds also accept a zoned date or today's UTC HH:MM.
#[must_use]
pub fn time_bound_ms(raw: &str, now_ms: i64) -> Option<i64> {
    let mut rest = raw.trim();
    if rest.len() != 5 {
        return parse_timestamp(rest, Source::Bound);
    }
    let hour = take_digits(&mut rest, 2)?;
    rest = rest.strip_prefix(':')?;
    let minute = take_digits(&mut rest, 2)?;
    if hour > 23 || minute > 59 {
        return None;
    }
    let time = i64::from(hour * 60 + minute) * 60_000;
    now_ms.checked_add(time - now_ms.rem_euclid(86_400_000))
}

#[derive(Clone, Copy)]
enum Source {
    Log,
    Bound,
}

fn parse_timestamp(mut rest: &str, source: Source) -> Option<i64> {
    let year = i64::from(take_digits(&mut rest, 4)?);
    rest = rest.strip_prefix('-')?;
    let month: u32 = take_digits(&mut rest, 2)?;
    rest = rest.strip_prefix('-')?;
    let day: u32 = take_digits(&mut rest, 2)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Time-of-day and zone are optional: a date-only timestamp is UTC
    // midnight, matching `Date.parse("2026-09-10")`.
    let mut hour = 0u32;
    let mut minute = 0u32;
    let mut second = 0u32;
    let mut millis = 0i64;
    let mut offset_ms = 0i64;
    if let Some(after_date) = rest.strip_prefix(['T', ' ']) {
        rest = after_date;
        hour = take_digits(&mut rest, 2)?;
        rest = rest.strip_prefix(':')?;
        minute = take_digits(&mut rest, 2)?;
        if let Some(after_minute) = rest.strip_prefix(':') {
            rest = after_minute;
            second = take_digits(&mut rest, 2)?;
            if let Some(after_seconds) = rest.strip_prefix('.') {
                rest = after_seconds;
                let len = rest.bytes().take_while(u8::is_ascii_digit).count();
                // Logs truncate sub-millisecond precision; bounds reject it.
                if len == 0 || (len > 3 && matches!(source, Source::Bound)) {
                    return None;
                }
                let scale = match len {
                    1 => 100,
                    2 => 10,
                    _ => 1,
                };
                millis = rest[..len.min(3)].parse::<i64>().ok()? * scale;
                rest = &rest[len..];
            }
        }
    } else if matches!(source, Source::Log) && !rest.is_empty() {
        return None;
    }
    if !rest.is_empty() && rest != "Z" {
        let sign = match rest.chars().next()? {
            '+' => 1i64,
            '-' => -1i64,
            _ => return None,
        };
        rest = &rest[1..];
        let zone_hour = take_digits(&mut rest, 2)?;
        let zone_minute = if rest.is_empty() {
            0u32
        } else {
            rest = rest.strip_prefix(':').unwrap_or(rest);
            take_digits(&mut rest, 2)?
        };
        if !rest.is_empty() || zone_hour > 23 || zone_minute > 59 {
            return None;
        }
        offset_ms = sign * (i64::from(zone_hour) * 3_600_000 + i64::from(zone_minute) * 60_000);
    }
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    // The date must round-trip: `2026-02-31` is not a day (Date.parse
    // returns NaN there; the line is skipped as unreadable).
    if civil_from_days(days) != (year, month, day) {
        return None;
    }
    Some(
        days * 86_400_000
            + i64::from(hour) * 3_600_000
            + i64::from(minute) * 60_000
            + i64::from(second) * 1_000
            + millis
            - offset_ms,
    )
}

/// UTC year, month, day, hour, minute and second for epoch milliseconds.
#[must_use]
pub fn utc_parts(ms: i64) -> (i64, u32, u32, i64, i64, i64) {
    let (year, month, day) = civil_from_days(ms.div_euclid(86_400_000));
    let seconds = ms.rem_euclid(86_400_000) / 1_000;
    (
        year,
        month,
        day,
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
    )
}

/// Take exactly `len` ASCII digits off the front of `rest`.
fn take_digits(rest: &mut &str, len: usize) -> Option<u32> {
    let bytes = rest.as_bytes();
    if bytes.len() < len || !bytes[..len].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let value = rest[..len].parse().ok()?;
    *rest = &rest[len..];
    Some(value)
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's
/// `days_from_civil`); `None` for a date outside the i64 epoch-day range.
fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    let month = i64::from(month);
    let day = i64::from(day);
    if !(-999_999_999..=999_999_999).contains(&year) {
        return None;
    }
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// `(year, month, day)` for days since 1970-01-01 (Howard Hinnant's
/// `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    let month = u32::try_from(month).expect("month of a civil date is 1..=12");
    let day = u32::try_from(day).expect("day of a civil date is 1..=31");
    (year, month, day)
}

/// Parse one `agent.jsonl` line; malformed lines return `None` (TS
/// `parseIncidentLogLine`).
pub fn parse_incident_log_line(line: &str) -> Option<IncidentLogEntry> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let serde_json::Value::Object(record) = serde_json::from_str(trimmed).ok()? else {
        return None;
    };
    let ts = record.get("ts")?.as_str()?;
    let msg = record.get("msg")?.as_str()?.to_string();
    let time_ms = timestamp_to_ms(ts)?;
    Some(IncidentLogEntry {
        time_ms,
        level: record
            .get("level")
            .and_then(serde_json::Value::as_str)
            .map_or(LogLevel::Warn, LogLevel::parse),
        component: record
            .get("component")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
        msg,
        socket_path: record
            .get("socketPath")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string),
        pid: record.get("pid").and_then(pid_number),
        fields: record,
    })
}

/// The pid field accepts any integral JSON number (the daemon writes
/// integer pids; a non-integral one is not a pid sighting).
// Only whole JSON numbers reach the cast (fract filter); the saturating
// `as` is the lenient contract for out-of-range pids.
#[allow(clippy::cast_possible_truncation)]
fn pid_number(value: &serde_json::Value) -> Option<i64> {
    value.as_i64().or_else(|| {
        value
            .as_f64()
            .filter(|n| n.fract() == 0.0)
            .map(|n| n as i64)
    })
}

/// Parse one per-daemon log line: `[<ISO>] supervisor: <msg>` or
/// `[<ISO>] <msg>` (TS `parseIncidentDaemonLogLine`; the shape
/// [`IncidentShape::DaemonLine`]).
#[must_use]
pub fn parse_incident_daemon_log_line(
    rules: IncidentRules,
    line: &str,
) -> Option<IncidentLogEntry> {
    let fit = (rules.first)(line.trim(), &[IncidentShape::DaemonLine])?;
    let ts = fit.get(1)?;
    let rest = fit.get(2)?;
    if ts.is_empty() || rest.trim().is_empty() {
        return None;
    }
    let time_ms = timestamp_to_ms(ts)?;
    let supervisor_line = rest.starts_with("supervisor:");
    let msg = if supervisor_line {
        rest.strip_prefix("supervisor:")?.trim()
    } else {
        rest
    };
    if msg.is_empty() {
        return None;
    }
    Some(IncidentLogEntry {
        time_ms,
        level: LogLevel::Warn,
        component: if supervisor_line {
            "coding-agent.daemon-supervisor".to_string()
        } else {
            "coding-agent.daemon".to_string()
        },
        msg: msg.to_string(),
        socket_path: None,
        pid: None,
        fields: serde_json::Map::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_and_log_timestamps_differ_in_precision_and_date_only_zones() {
        let fine = "1970-01-01T00:00:00.1234Z";
        assert_eq!(timestamp_to_ms(fine), Some(123));
        assert_eq!(time_bound_ms(fine, 0), None);
        assert_eq!(timestamp_to_ms("1970-01-01+01"), None);
        assert_eq!(time_bound_ms("1970-01-01+01", 0), Some(-3_600_000));
    }

    #[test]
    fn timestamp_parses_the_daemon_shapes() {
        assert_eq!(
            timestamp_to_ms("2026-09-10T20:00:00.000Z"),
            Some(1_789_070_400_000)
        );
        // The motivating incident's window (the TS test's `Date.parse`
        // ground truth).
        assert_eq!(
            timestamp_to_ms("2026-09-10T20:00:00Z"),
            Some(1_789_070_400_000)
        );
        // Date-only is UTC midnight.
        assert_eq!(timestamp_to_ms("2026-09-10"), Some(1_788_998_400_000));
        // Fractional seconds scale.
        assert_eq!(
            timestamp_to_ms("2026-09-10T20:00:00.7Z"),
            Some(1_789_070_400_700)
        );
        assert_eq!(
            timestamp_to_ms("2026-09-10T20:00:00.764Z"),
            Some(1_789_070_400_764)
        );
        // A zone offset shifts.
        assert_eq!(
            timestamp_to_ms("2026-09-10T22:02+02:00"),
            Some(1_789_070_520_000)
        );
        assert_eq!(
            timestamp_to_ms("2026-09-10T22:02+0200"),
            Some(1_789_070_520_000)
        );
        // Pre-epoch timestamps stay exact.
        assert_eq!(timestamp_to_ms("1969-12-31T23:59:59.999Z"), Some(-1));
    }

    #[test]
    fn timestamp_rejects_impossible_and_malformed_values() {
        assert_eq!(timestamp_to_ms("not-a-timestamp"), None);
        assert_eq!(timestamp_to_ms(""), None);
        assert_eq!(timestamp_to_ms("2026-13-01"), None);
        assert_eq!(timestamp_to_ms("2026-09-32"), None);
        assert_eq!(timestamp_to_ms("2026-02-31T00:00:00Z"), None);
        assert_eq!(timestamp_to_ms("2026-09-10T25:00:00Z"), None);
        assert_eq!(timestamp_to_ms("2026-09-10T20:00:00."), None);
        assert_eq!(timestamp_to_ms("2026-09-10T20:00:00+25:00"), None);
        assert_eq!(timestamp_to_ms("2026-09-10T20:00:00+02:60"), None);
    }

    #[test]
    fn log_line_parses_the_structured_record() {
        let entry = parse_incident_log_line(
            r#"{"ts":"2026-09-10T20:02:53.374Z","level":"error","component":"ai.provider","pid":53615,"msg":"provider stream failure","kind":"rate_limit","status":429}"#,
        )
        .expect("valid line");
        assert_eq!(entry.time_ms, 1_789_070_573_374);
        assert_eq!(entry.level, LogLevel::parse("error"));
        assert_eq!(entry.component, "ai.provider");
        assert_eq!(entry.pid, Some(53615));
        assert_eq!(entry.socket_path, None);
        assert_eq!(
            entry.fields.get("kind").and_then(serde_json::Value::as_str),
            Some("rate_limit")
        );
        assert_eq!(
            entry
                .fields
                .get("status")
                .and_then(serde_json::Value::as_i64),
            Some(429)
        );
    }

    #[test]
    fn log_line_defaults_level_and_component() {
        let entry = parse_incident_log_line(r#"{"ts":"2026-09-10T20:00:00Z","msg":"hi"}"#)
            .expect("valid line");
        assert_eq!(entry.level, LogLevel::Warn);
        assert_eq!(entry.component, "unknown");
    }

    #[test]
    fn log_line_skips_malformed_records() {
        assert!(parse_incident_log_line("").is_none());
        assert!(parse_incident_log_line("   ").is_none());
        assert!(parse_incident_log_line("this is not json").is_none());
        assert!(parse_incident_log_line(r#"{"noTs":true,"msg":"missing ts"}"#).is_none());
        assert!(parse_incident_log_line(r#"{"ts":123,"msg":"ts must be a string"}"#).is_none());
        assert!(parse_incident_log_line(r#"{"ts":"garbage","msg":true}"#).is_none());
        assert!(parse_incident_log_line(r#"{"ts":"2026-09-10T20:00:00Z"}"#).is_none());
        assert!(parse_incident_log_line(r#"["an","array"]"#).is_none());
    }
}
