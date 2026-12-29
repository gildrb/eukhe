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
    step
      .parse::<u32>()
      .map_or(CronField::Other, CronField::Step)
  } else {
    field
      .parse::<u32>()
      .map_or(CronField::Other, CronField::Value)
  }
}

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
  let mut fields = trimmed.split_whitespace();
  let [Some(minute), Some(hour), Some(day), Some("*"), Some(weekday), None] =
    std::array::from_fn(|_| fields.next())
  else {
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
