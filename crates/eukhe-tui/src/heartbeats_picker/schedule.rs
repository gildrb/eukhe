//! The schedule interpreter (moved with its concern): the small cron-field
//! vocabulary and the human-readable schedule forms the interval column and the
//! drill-in render from (the storage format stays the raw cron).

/// The interpreted form of one cron field: `*`, `*/n`, a single value,
/// or anything else the small interpreter below does not cover (lists,
/// ranges -- those keep the raw expression).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CronField {
    Any,
    Step(u32),
    Value(u32),
    Other,
}

fn parse_cron_field(field: &str) -> CronField {
    if field == "*" {
        CronField::Any
    } else if let Some(step) = field.strip_prefix("*/") {
        step.parse::<u32>()
            .map_or(CronField::Other, CronField::Step)
    } else {
        field
            .parse::<u32>()
            .map_or(CronField::Other, CronField::Value)
    }
}

/// The day name for one cron day-of-week value (`0`/`7` Sunday through
/// `6` Saturday).
fn cron_day_name(value: u32) -> Option<&'static str> {
    const DAYS: [&str; 8] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    DAYS.get(value as usize).copied()
}

/// The human-readable form of one schedule expression for the interval
/// column (the operator's 2026-09-24 ruling: "cron format is not human
/// readable"). The storage format stays the raw cron -- this is
/// render-side only, and the drill-in keeps the raw expression beside
/// the interpretation. The natural-language schedules (`every 10m`,
/// `in 2h`, `at <date>`) pass through unchanged, the five-field cron
/// forms interpret into their plain-English meaning (`*/2 * * * *` is
/// "every 2 minutes", `0 9 * * 1` is "Mondays 09:00", the stored
/// `@hourly`/`@daily` aliases expand at creation into the five-field
/// forms they mean), and anything the interpreter cannot cover falls
/// back to the raw expression.
#[must_use]
pub fn human_schedule(expression: &str) -> String {
    use CronField::{Any, Step, Value};
    let trimmed = expression.trim();
    match trimmed {
        "@hourly" => return "hourly".to_string(),
        "@daily" | "@midnight" => return "daily".to_string(),
        "@weekly" => return "weekly".to_string(),
        "@monthly" => return "monthly".to_string(),
        "@yearly" | "@annually" => return "yearly".to_string(),
        _ => {}
    }
    // Exactly five fields, with no restriction on the month.
    let mut fields = trimmed.split_whitespace();
    let [Some(minute), Some(hour), Some(day), Some("*"), Some(weekday), None] =
        std::array::from_fn(|_| fields.next())
    else {
        // The passthrough stays the expression itself (a natural-language
        // schedule already reads), trimmed: a whitespace-padded wire value
        // must never render its padding into the column (or twice, via
        // the pair's raw-append fallback).
        return trimmed.to_string();
    };
    let fields = [minute, hour, day, weekday].map(parse_cron_field);
    match fields {
        [Any | Step(1), Any, Any, Any] => "every minute".to_string(),
        [Step(n), Any, Any, Any] => format!("every {n} minutes"),
        [Value(0), Step(1) | Any, Any, Any] => "hourly".to_string(),
        [Value(0), Step(n), Any, Any] => format!("every {n} hours"),
        [Value(m), Any, Any, Any] => format!("hourly at :{m:02}"),
        [Value(m), Value(h), Any, Any] => format!("daily {h:02}:{m:02}"),
        [Value(m), Value(h), Value(1), Any] => format!("monthly {h:02}:{m:02}"),
        [Value(m), Value(h), Any, Value(d)] => cron_day_name(d).map_or_else(
            || trimmed.to_string(),
            |day| format!("{day}s {h:02}:{m:02}"),
        ),
        _ => trimmed.to_string(),
    }
}
