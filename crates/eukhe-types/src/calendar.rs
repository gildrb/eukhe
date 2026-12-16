//! Proleptic Gregorian dates relative to 1970-01-01 (Howard Hinnant's civil calendar).

const ERA_DAYS: i64 = 146_097;
const EPOCH_OFFSET: i64 = 719_468;

/// Length of a calendar month (1–12).
#[must_use]
pub fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Whether the civil date exists, without rolling overflowing fields forward.
#[must_use]
pub fn valid_date(year: i64, month: u32, day: u32) -> bool {
    (1..=12).contains(&month)
        && (1..=days_in_month(year, i64::from(month))).contains(&i64::from(day))
}

/// Fixed-width fields before date and clock validation. Legacy rows allow
/// signed components; the daemon and gateway read unsigned ones.
pub struct UtcPrefix<'a, T> {
    pub year: i64,
    pub month: T,
    pub day: T,
    pub clock: [T; 3],
    pub suffix: &'a str,
}

impl<'a, T: std::str::FromStr> UtcPrefix<'a, T> {
    /// Read the first 19 bytes, with `T` or space between date and clock.
    #[must_use]
    pub fn parse(text: &'a str) -> Option<Self> {
        let (stamp, suffix) = text.split_at_checked(19)?;
        let bytes = stamp.as_bytes();
        if bytes[4] != b'-'
            || bytes[7] != b'-'
            || !matches!(bytes[10], b'T' | b' ')
            || bytes[13] != b':'
            || bytes[16] != b':'
        {
            return None;
        }
        // The ASCII separators and the checked split bound every field on both sides.
        Some(Self {
            year: stamp[..4].parse().ok()?,
            month: stamp[5..7].parse().ok()?,
            day: stamp[8..10].parse().ok()?,
            clock: [
                stamp[11..13].parse().ok()?,
                stamp[14..16].parse().ok()?,
                stamp[17..].parse().ok()?,
            ],
            suffix,
        })
    }
}

/// Signed milliseconds for the fixed-width UTC prefix of a daemon timestamp.
/// Accepts `T` or space; stops at the third fractional digit or the first non-digit.
#[must_use]
pub fn utc_prefix_ms(text: &str) -> Option<i64> {
    let stamp = UtcPrefix::<u32>::parse(text)?;
    let [hour, minute, second] = stamp.clock;
    if !valid_date(stamp.year, stamp.month, stamp.day) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let millis = if let Some(fraction) = stamp
        .suffix
        .strip_prefix('.')
        .filter(|part| !part.is_empty())
    {
        let mut digits = fraction.bytes().take_while(u8::is_ascii_digit);
        let hundreds = digits.next()? - b'0';
        let tens = digits.next().unwrap_or(b'0') - b'0';
        let ones = digits.next().unwrap_or(b'0') - b'0';
        i64::from(hundreds) * 100 + i64::from(tens * 10 + ones)
    } else {
        0
    };
    let days = days_from_civil(stamp.year, i64::from(stamp.month), i64::from(stamp.day));
    let seconds = hour * 3600 + minute * 60 + second;
    Some((days * 86_400 + i64::from(seconds)) * 1000 + millis)
}

/// Signed UTC days since 1970-01-01. The caller owns date validation:
/// a day past the end of a month rolls into the next month.
#[must_use]
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let (year, march_month) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * march_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * ERA_DAYS + day_of_era - EPOCH_OFFSET
}

/// UTC milliseconds for untrusted civil fields. Like `days_from_civil`, days
/// and clock components may roll over. Only the final timestamp must fit.
#[must_use]
pub fn checked_epoch_ms(
    year: i64,
    month: u8,
    day: i64,
    [hour, minute, second]: [i64; 3],
) -> Option<i64> {
    // Reduce to one Gregorian era before applying unbounded fields in i128.
    let first = days_from_civil(year.rem_euclid(400), i64::from(month), 1);
    let days = i128::from(year.div_euclid(400)) * i128::from(ERA_DAYS)
        + i128::from(first)
        + i128::from(day)
        - 1;
    let seconds =
        days * 86_400 + i128::from(hour) * 3600 + i128::from(minute) * 60 + i128::from(second);
    i64::try_from(seconds * 1000).ok()
}

/// `(year, month, day)` for a signed count of UTC days since the epoch.
#[must_use]
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    // Shift only the remainder to the March origin, so even the extreme
    // signed day counts fit. Each era contains exactly 400 years.
    let shifted = days.rem_euclid(ERA_DAYS) + EPOCH_OFFSET;
    let era = days.div_euclid(ERA_DAYS) + shifted / ERA_DAYS;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the nonnegative remainder is at most 146096"
    )]
    let day_of_era = (shifted % ERA_DAYS) as u32;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = era * 400 + i64::from(year_of_era);
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * march_month + 2) / 5 + 1;
    if march_month < 10 {
        (year, march_month + 3, day)
    } else {
        (year + 1, march_month - 9, day)
    }
}

/// Civil days for legacy `year-month-day` records. Days through 31 roll
/// into the following month. An i32 year covers every u64 millisecond date.
#[must_use]
pub fn parse_date_days(date: &str) -> Option<i64> {
    let (year, rest) = date.split_once('-')?;
    let (month, day) = rest.split_once('-')?;
    let year = year.parse::<i32>().ok()?;
    let month = month.parse().ok()?;
    let day = day.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(days_from_civil(i64::from(year), month, day))
}

/// Clock and explicit milliseconds east of UTC. Absent zone and `Z` are
/// distinct: schedules default to UTC, session listings require a zone.
#[must_use]
pub fn split_offset_ms(time: &str) -> Option<(&str, Option<i64>)> {
    if let Some(clock) = time.strip_suffix('Z') {
        return Some((clock, Some(0)));
    }
    let (clock, sign, offset) = if let Some((clock, offset)) = time.rsplit_once('+') {
        (clock, 1, offset)
    } else if let Some((clock, offset)) =
        time.rsplit_once('-').filter(|(clock, _)| !clock.is_empty())
    {
        (clock, -1, offset)
    } else {
        return Some((time, None));
    };
    let mut fields = offset.split(':');
    let hours = fields.next()?.parse::<i32>().ok()?;
    let minutes = fields.next().unwrap_or("0").parse::<i32>().ok()?;
    let millis = (i64::from(hours) * 60 + i64::from(minutes)) * 60_000;
    Some((clock, Some(sign * millis)))
}

/// Milliseconds from the first three digits of a nonempty fractional field.
#[must_use]
pub fn fraction_ms(fraction: &str) -> Option<u32> {
    let width = fraction.len().min(3);
    let digits = fraction.get(..width)?.parse::<u32>().ok()?;
    Some(digits * 10_u32.pow(3 - u32::try_from(width).ok()?))
}
