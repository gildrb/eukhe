//! The `/heartbeat` command language (TS `parseHeartbeatCommand` and
//! `normalizeHeartbeatSchedule` in core/cron-jobs.ts): the client parses the
//! command it sends, the daemon normalizes the schedule a `heartbeat_set`
//! carries, and the cron core shares the duration-unit vocabulary.

/// The schedule a heartbeat set without one runs on.
pub const DEFAULT_HEARTBEAT_SCHEDULE: &str = "every 5m";

const ONE_SECOND_MS: u64 = 1000;
const ONE_MINUTE_MS: u64 = 60 * ONE_SECOND_MS;

const USAGE: &str = "Usage: /heartbeat [--every <interval>] [--steer|--follow-up] <instruction>";
const INVALID_DELIVERY: &str = "Heartbeat delivery mode must be \"steer\" or \"follow_up\"";

/// Parsed `/heartbeat` command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedHeartbeatCommand {
    Status,
    Pause,
    Resume,
    Clear,
    Set {
        schedule: String,
        instruction: String,
        /// The wire delivery mode (`steer` / `follow_up`); `None` leaves
        /// the daemon's default.
        delivery_mode: Option<&'static str>,
    },
}

/// The milliseconds one duration unit spans; seconds only where
/// `allow_seconds` (recurring intervals, not one-shot delays).
#[must_use]
pub fn unit_multiplier(unit: &str, allow_seconds: bool) -> Option<u64> {
    let unit = unit.trim();
    let seconds = allow_seconds && matches!(unit, "s" | "sec" | "secs" | "second" | "seconds");
    if seconds {
        return Some(ONE_SECOND_MS);
    }
    if matches!(unit, "m" | "min" | "mins" | "minute" | "minutes") {
        return Some(ONE_MINUTE_MS);
    }
    if matches!(unit, "h" | "hr" | "hrs" | "hour" | "hours") {
        return Some(60 * ONE_MINUTE_MS);
    }
    if matches!(unit, "d" | "day" | "days") {
        return Some(24 * 60 * ONE_MINUTE_MS);
    }
    None
}

/// `<digits> <unit?>` with the unit optionally attached (`10m`, `10 m`).
#[must_use]
pub fn split_amount_unit(rest: &str) -> Option<(u64, &str)> {
    let rest = rest.trim();
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (amount, suffix) = rest.split_at(digits);
    let amount = amount.parse().ok()?;
    let unit = suffix.trim_start();
    if !suffix.starts_with(char::is_whitespace) && !unit.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    Some((amount, unit))
}

fn is_interval(text: &str) -> bool {
    split_amount_unit(text).is_some_and(|(_, unit)| unit_multiplier(unit, true).is_some())
}

/// TS `normalizeHeartbeatSchedule`: no schedule is the default one, and a
/// bare duration (`10m`) is the interval `every 10m`.
#[must_use]
pub fn normalize_heartbeat_schedule(input: Option<&str>) -> String {
    let text = input.map(str::trim).filter(|text| !text.is_empty());
    let Some(text) = text else {
        return DEFAULT_HEARTBEAT_SCHEDULE.to_string();
    };
    if is_interval(text) {
        format!("every {text}")
    } else {
        text.to_owned()
    }
}

/// Parse a `/heartbeat ...` command body.
///
/// # Errors
///
/// Returns an error when the command body is malformed: an unknown delivery
/// mode is given, an `--every` option is used without an interval value, or
/// the command ends with no instruction to set.
pub fn parse_heartbeat_command(input: &str) -> anyhow::Result<ParsedHeartbeatCommand> {
    let text = input
        .strip_prefix("/heartbeat")
        .filter(|rest| rest.chars().next().is_none_or(char::is_whitespace))
        .map_or_else(|| input.trim(), str::trim_start)
        .trim_end();
    if text.is_empty() || text == "status" {
        return Ok(ParsedHeartbeatCommand::Status);
    }
    if text == "pause" {
        return Ok(ParsedHeartbeatCommand::Pause);
    }
    if text == "resume" {
        return Ok(ParsedHeartbeatCommand::Resume);
    }
    if text == "clear" || text == "stop" {
        return Ok(ParsedHeartbeatCommand::Clear);
    }
    let (leading_mode, rest) = consume_delivery_option(text)?;
    let schedule = consume_every_option(rest)?.or_else(|| consume_leading_every_schedule(rest));
    let (interval, delivery_mode, instruction) = if let Some((interval, remainder)) = schedule {
        let (mode, instruction) = consume_delivery_option(remainder)?;
        (Some(interval), mode.or(leading_mode), instruction)
    } else {
        (None, leading_mode, rest)
    };
    if instruction.is_empty() {
        anyhow::bail!(USAGE);
    }
    Ok(ParsedHeartbeatCommand::Set {
        schedule: interval.unwrap_or_else(|| DEFAULT_HEARTBEAT_SCHEDULE.to_owned()),
        instruction: instruction.to_owned(),
        delivery_mode,
    })
}

fn consume_delivery_option(text: &str) -> anyhow::Result<(Option<&'static str>, &str)> {
    let mut rest = text.trim();
    let lower = rest.to_lowercase();
    if lower == "--deliver" || lower.ends_with(" --deliver") {
        anyhow::bail!(INVALID_DELIVERY);
    }
    let mut delivery_mode = None;
    while let Some((mode, remaining)) = consume_leading_delivery_flag(rest)? {
        delivery_mode = Some(mode);
        rest = remaining.trim();
    }
    let mut trailing_delivery_mode = None;
    while let Some((mode, remaining)) = consume_trailing_delivery_flag(rest)? {
        // Consume all trailing flags but keep the rightmost (textually latest).
        trailing_delivery_mode = trailing_delivery_mode.or(Some(mode));
        rest = remaining.trim();
    }
    Ok((trailing_delivery_mode.or(delivery_mode), rest))
}

fn consume_leading_delivery_flag(text: &str) -> anyhow::Result<Option<(&'static str, &str)>> {
    let Some(after_dash) = text.strip_prefix("--") else {
        return Ok(None);
    };
    if let Some(value) = after_dash.strip_prefix("deliver") {
        let value = option_value(value).unwrap_or_default();
        let (token, remainder) = split_first_token(value);
        return Ok(Some((parse_delivery_mode_token(token)?, remainder)));
    }
    for (token, mode) in [
        ("steer", "steer"),
        ("follow-up", "follow_up"),
        ("follow_up", "follow_up"),
    ] {
        if let Some(rest) = after_dash.strip_prefix(token) {
            if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
                anyhow::bail!(INVALID_DELIVERY);
            }
            return Ok(Some((mode, rest)));
        }
    }
    Ok(None)
}

fn option_value(suffix: &str) -> Option<&str> {
    suffix
        .strip_prefix('=')
        .or_else(|| suffix.strip_prefix(char::is_whitespace))
}

fn split_first_token(value: &str) -> (&str, &str) {
    value
        .split_once(char::is_whitespace)
        .map_or((value, ""), |(token, rest)| (token, rest.trim_start()))
}

fn consume_trailing_delivery_flag(text: &str) -> anyhow::Result<Option<(&'static str, &str)>> {
    let lower = text.to_lowercase();
    for prefix in [" --deliver ", " --deliver="] {
        if let Some(index) = lower.rfind(prefix) {
            let token = text[index + prefix.len()..].trim();
            if !token.is_empty() && !token.contains(char::is_whitespace) {
                return Ok(Some((parse_delivery_mode_token(token)?, &text[..index])));
            }
        }
    }
    for suffix in [" --follow-up", " --follow_up", " --steer"] {
        if let Some(index) = lower.rfind(suffix) {
            if index + suffix.len() == text.len() {
                return Ok(Some((
                    parse_delivery_mode_token(&suffix[3..])?,
                    &text[..index],
                )));
            }
        }
    }
    Ok(None)
}

fn parse_delivery_mode_token(token: &str) -> anyhow::Result<&'static str> {
    let normalized = token.to_lowercase().replace('-', "_");
    match normalized.as_str() {
        "steer" => Ok("steer"),
        "follow_up" => Ok("follow_up"),
        _ => Err(anyhow::anyhow!(INVALID_DELIVERY)),
    }
}

fn consume_every_option(text: &str) -> anyhow::Result<Option<(String, &str)>> {
    let Some(suffix) = text.strip_prefix("--every") else {
        return Ok(None);
    };
    let Some(value) = option_value(suffix) else {
        if suffix.is_empty() {
            anyhow::bail!(USAGE);
        }
        // No separator: "--everyfoo" is not an every option.
        return Ok(None);
    };
    let (interval, remainder) = if let Some(quote @ ('"' | '\'')) = value.chars().next() {
        let quoted = &value[1..];
        quoted.split_once(quote).unwrap_or((quoted, ""))
    } else {
        split_first_token(value)
    };
    if interval.is_empty() {
        anyhow::bail!(USAGE);
    }
    Ok(Some((
        normalize_heartbeat_schedule(Some(interval)),
        remainder,
    )))
}

fn consume_leading_every_schedule(text: &str) -> Option<(String, &str)> {
    let lower = text.to_lowercase();
    for prefix in ["every ", "each "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let first_token = rest.split_whitespace().next()?;
            if !is_interval(first_token) {
                continue;
            }
            let consumed = (prefix.len() + first_token.len()).min(text.len());
            let remainder = text[consumed..].trim();
            // Strip a standalone "--" separator, never a flag.
            let remainder = remainder
                .strip_prefix("--")
                .filter(|after| after.is_empty() || after.starts_with(char::is_whitespace))
                .map_or(remainder, str::trim);
            let interval = format!("{prefix}{first_token}");
            return Some((interval, remainder));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `Set` a valid instruction parses to, as (schedule, instruction, delivery mode).
    fn parsed_set(input: &str) -> (String, String, Option<&'static str>) {
        match parse_heartbeat_command(input).unwrap() {
            ParsedHeartbeatCommand::Set {
                schedule,
                instruction,
                delivery_mode,
            } => (schedule, instruction, delivery_mode),
            other => panic!("expected set for {input:?}, got {other:?}"),
        }
    }

    fn set(
        schedule: &str,
        instruction: &str,
        delivery_mode: Option<&'static str>,
    ) -> (String, String, Option<&'static str>) {
        (schedule.to_string(), instruction.to_string(), delivery_mode)
    }

    #[test]
    fn heartbeat_command_parses_the_subcommands() {
        use ParsedHeartbeatCommand::*;
        assert_eq!(parse_heartbeat_command("status").unwrap(), Status);
        assert_eq!(parse_heartbeat_command("/heartbeat").unwrap(), Status);
        assert_eq!(
            parse_heartbeat_command("/heartbeat status").unwrap(),
            Status
        );
        assert_eq!(parse_heartbeat_command("/heartbeat pause").unwrap(), Pause);
        assert_eq!(
            parse_heartbeat_command("/heartbeat resume").unwrap(),
            Resume
        );
        assert_eq!(parse_heartbeat_command("/heartbeat stop").unwrap(), Clear);
        assert_eq!(parse_heartbeat_command("/heartbeat clear").unwrap(), Clear);
    }

    #[test]
    fn heartbeat_command_parses_the_schedule_forms() {
        // Bare instruction uses the default schedule.
        assert_eq!(
            parsed_set("/heartbeat check the build"),
            set("every 5m", "check the build", None)
        );
        // --every with bare and quoted values.
        assert_eq!(
            parsed_set("/heartbeat --every 10m keep going"),
            set("every 10m", "keep going", None)
        );
        assert_eq!(
            parsed_set("/heartbeat --every=\"15 m\" watch things"),
            set("every 15 m", "watch things", None)
        );
        // Leading schedule form, as the command hint advertises it.
        assert_eq!(
            parsed_set("/heartbeat every 2h sweep logs"),
            set("every 2h", "sweep logs", None)
        );
        assert_eq!(
            parsed_set("every 1m say hi"),
            set("every 1m", "say hi", None)
        );
        assert_eq!(
            parsed_set("every 1m --follow-up say hi"),
            set("every 1m", "say hi", Some("follow_up"))
        );
    }

    #[test]
    fn heartbeat_command_parses_the_delivery_flags() {
        // Leading, trailing, and --deliver forms.
        for (input, mode) in [
            ("/heartbeat --steer --every 5m ping", "steer"),
            ("/heartbeat --every 5m ping --follow-up", "follow_up"),
            ("/heartbeat --deliver=steer --every 5m ping", "steer"),
            (
                "/heartbeat --deliver follow_up --every 5m ping",
                "follow_up",
            ),
        ] {
            assert_eq!(
                parsed_set(input),
                set("every 5m", "ping", Some(mode)),
                "{input}"
            );
        }
    }

    #[test]
    fn heartbeat_command_rejects_like_the_ts_command() {
        // Missing instruction and a bad delivery mode are the TS errors.
        for (input, error) in [
            ("/heartbeat --every 10m", USAGE),
            ("/heartbeat every 1m", USAGE),
            ("/heartbeat --deliver loud ping", INVALID_DELIVERY),
        ] {
            assert_eq!(
                parse_heartbeat_command(input).unwrap_err().to_string(),
                error,
                "{input}"
            );
        }
    }

    #[test]
    fn heartbeat_schedules_normalize() {
        assert_eq!(normalize_heartbeat_schedule(None), "every 5m");
        assert_eq!(normalize_heartbeat_schedule(Some("  ")), "every 5m");
        assert_eq!(normalize_heartbeat_schedule(Some("10m")), "every 10m");
        assert_eq!(
            normalize_heartbeat_schedule(Some("90 seconds")),
            "every 90 seconds"
        );
        assert_eq!(normalize_heartbeat_schedule(Some("* * * * *")), "* * * * *");
    }
}
