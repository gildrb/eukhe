//! Local wall-clock time: an instant broken down in the process time zone
//! (`TZ`, else the system zone). The chat memory files its log by local day
//! and reports message times in local time (`memory` module).

use std::io;
use std::time::{SystemTime, UNIX_EPOCH};

/// One instant broken down in the local time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i64,
    /// 1-12.
    pub month: u32,
    /// 1-31.
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millisecond: u32,
    /// Seconds east of UTC at this instant.
    pub offset_seconds: i64,
}

impl LocalTime {
    /// The local calendar day, `YYYY-MM-DD`.
    #[must_use]
    pub fn date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// RFC 3339 with milliseconds and the local offset, for example
    /// `2026-10-05T09:32:11.123+02:00`.
    #[must_use]
    pub fn rfc3339(&self) -> String {
        let sign = if self.offset_seconds < 0 { '-' } else { '+' };
        let offset = self.offset_seconds.unsigned_abs();
        format!(
            "{}T{:02}:{:02}:{:02}.{:03}{sign}{:02}:{:02}",
            self.date(),
            self.hour,
            self.minute,
            self.second,
            self.millisecond,
            offset / 3600,
            offset % 3600 / 60,
        )
    }
}

/// The local time of `instant`.
///
/// # Errors
///
/// Returns an error when the instant precedes the Unix epoch or the time
/// zone database cannot convert it.
pub fn local_time(instant: SystemTime) -> io::Result<LocalTime> {
    let since_epoch = instant
        .duration_since(UNIX_EPOCH)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let seconds = i64::try_from(since_epoch.as_secs())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let zoned = jiff::Timestamp::from_second(seconds)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?
        .to_zoned(jiff::tz::TimeZone::system());
    let field = |value: i8| {
        u32::try_from(value).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    };
    Ok(LocalTime {
        year: i64::from(zoned.year()),
        month: field(zoned.month())?,
        day: field(zoned.day())?,
        hour: field(zoned.hour())?,
        minute: field(zoned.minute())?,
        second: field(zoned.second())?,
        millisecond: since_epoch.subsec_millis(),
        offset_seconds: i64::from(zoned.offset().seconds()),
    })
}

/// Parse a UTC ISO-8601 instant, `YYYY-MM-DDTHH:MM:SS[.fff]Z` (the form
/// session files store). `None` for any other shape.
#[must_use]
pub fn parse_utc_iso(text: &str) -> Option<SystemTime> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let days = eukhe_types::calendar::parse_date_days(date)?;
    let (clock, fraction) = time.split_once('.').unwrap_or((time, ""));
    let mut clock_parts = clock.split(':');
    let hour: i32 = clock_parts.next()?.parse().ok()?;
    let minute: i32 = clock_parts.next()?.parse().ok()?;
    let second: i32 = clock_parts.next()?.parse().ok()?;
    if clock_parts.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // Session times pad the field before parsing, including an empty field.
    let mut digits = *b"000";
    let width = fraction.len().min(digits.len());
    digits[..width].copy_from_slice(&fraction.as_bytes()[..width]);
    let millis = std::str::from_utf8(&digits).ok()?.parse::<u64>().ok()?;
    let seconds =
        days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second);
    let seconds = u64::try_from(seconds).ok()?;
    UNIX_EPOCH.checked_add(std::time::Duration::from_millis(
        seconds.checked_mul(1000)?.checked_add(millis)?,
    ))
}
