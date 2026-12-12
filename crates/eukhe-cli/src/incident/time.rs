//! `--since`/`--until` time parsing and the timeline's UTC stamp (TS
//! `parseIncidentTimeBound` / `formatIncidentTime`).

use super::IncidentUsageError;
use eukhe_types::incident::{time_bound_ms, utc_parts};

/// Milliseconds since the Unix epoch (the TS `Date` time value).
pub(crate) type EpochMs = i64;

/// Parse a `--since`/`--until` bound. Times without a timezone are read
/// as UTC, matching the timestamps the daemon logs; "20:02" means today
/// at 20:02 UTC (TS `parseIncidentTimeBound`).
///
/// # Errors
///
/// Returns [`IncidentUsageError`] for a value that is not an ISO
/// date-time, a date, or a bare `HH:MM` today, or for an impossible date
/// or an invalid timezone offset.
pub(crate) fn parse_incident_time_bound(
    value: &str,
    now_ms: EpochMs,
    flag: &str,
) -> Result<EpochMs, IncidentUsageError> {
    let raw = value.trim();
    if raw.is_empty() {
        return Err(IncidentUsageError(format!("{flag} requires a time.")));
    }
    let invalid = || {
        IncidentUsageError(format!(
            "Invalid time for {flag}: \"{value}\". Use \"2026-09-16T20:02\", \"2026-09-16\", or \"20:02\" (today, UTC)."
        ))
    };
    time_bound_ms(raw, now_ms).ok_or_else(invalid)
}

/// `MM-DD HH:MM:SS` of the instant, UTC (TS `formatIncidentTime`).
pub(crate) fn format_incident_time(ms: EpochMs) -> String {
    let (_, month, day, hour, minute, second) = utc_parts(ms);
    format!("{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `new Date("2026-09-16T22:30:00Z")`.
    const NOW: i64 = 1_789_597_800_000; // 2026-09-16T22:30:00Z

    #[test]
    fn parses_iso_datetimes_dates_and_bare_times_as_utc() {
        assert_eq!(
            parse_incident_time_bound("2026-09-16T20:02", NOW, "--since").expect("bound"),
            1_789_588_920_000
        );
        assert_eq!(
            parse_incident_time_bound("2026-09-16", NOW, "--since").expect("bound"),
            1_789_516_800_000
        );
        // "20:02" reads as today (2026-09-16) at 20:02 UTC.
        assert_eq!(
            parse_incident_time_bound("20:02", NOW, "--since").expect("bound"),
            1_789_588_920_000
        );
        assert_eq!(
            parse_incident_time_bound("2026-09-16T20:02:53Z", NOW, "--since").expect("bound"),
            1_789_588_973_000
        );
        assert_eq!(
            parse_incident_time_bound("2026-09-16T22:02+02:00", NOW, "--since").expect("bound"),
            1_789_588_920_000
        );
    }

    #[test]
    fn accepts_fractional_seconds_pasted_from_the_log() {
        assert_eq!(
            parse_incident_time_bound("2026-09-16T20:02:39.764Z", NOW, "--since").expect("bound"),
            1_789_588_959_764
        );
        assert_eq!(
            parse_incident_time_bound("2026-09-16T20:02:39.764", NOW, "--since").expect("bound"),
            1_789_588_959_764
        );
        assert_eq!(
            parse_incident_time_bound("2026-09-16T20:02:39.7", NOW, "--since").expect("bound"),
            1_789_588_959_700
        );
    }

    #[test]
    fn rejects_invalid_offset_minutes() {
        // RFC 3339 offsets allow minutes 00-59 only; +00:60 must not shift
        // by an hour.
        for garbage in [
            "2026-09-16T20:02+00:60",
            "2026-09-16T20:02-05:90",
            "2026-09-16T20:02+24:00",
        ] {
            assert!(
                parse_incident_time_bound(garbage, NOW, "--since").is_err(),
                "{garbage}"
            );
        }
        assert_eq!(
            parse_incident_time_bound("2026-09-16T20:02+05:45", NOW, "--since").expect("bound"),
            1_789_568_220_000
        );
        // A zone-less offset without minutes (`+05`) is a legal hour
        // offset (TS `digits.slice(2) || 0`).
        assert_eq!(
            parse_incident_time_bound("2026-09-16T20:02+05", NOW, "--since").expect("bound"),
            1_789_570_920_000
        );
    }

    #[test]
    fn rejects_garbage_and_impossible_dates_with_a_clear_usage_error() {
        for garbage in [
            "yesterday",
            "2026-13-01",
            "2026-09-32",
            "25:00",
            "2026-09-16T",
            "2026-02-31",
            "2026-09-16T25:00",
            "2026-09-16T20:99",
            "",
            "   ",
        ] {
            assert!(
                parse_incident_time_bound(garbage, NOW, "--since").is_err(),
                "{garbage}"
            );
        }
        let error = parse_incident_time_bound("garbage", NOW, "--since").unwrap_err();
        assert!(error.to_string().contains("--since"), "{error}");
        assert!(error.to_string().contains("20:02"), "{error}");
        // An empty value names the flag.
        let empty = parse_incident_time_bound("", NOW, "--until").unwrap_err();
        assert_eq!(empty.to_string(), "--until requires a time.");
    }

    #[test]
    fn formats_the_utc_stamp() {
        assert_eq!(format_incident_time(1_789_070_550_000), "09-10 20:02:30");
        assert_eq!(format_incident_time(1_767_225_600_000), "01-01 00:00:00");
    }
}
