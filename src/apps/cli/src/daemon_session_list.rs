use eukhe_core::storage::history::discovery::{normalize_hex_session_id, tail};
use serde_json::{json, Value};

const DISPLAY_ID_LENGTH: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ListStatus {
  Working,
  Idle,
  Archived,
}

impl ListStatus {
  fn of(lifecycle: &str, activity: &str) -> Self {
    match (lifecycle, activity) {
      ("archived", _) => Self::Archived,
      (_, "working") => Self::Working,
      _ => Self::Idle,
    }
  }

  fn label(self) -> &'static str {
    match self {
      Self::Working => "working",
      Self::Idle => "idle",
      Self::Archived => "archived",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum SessionListError {
  #[error("malformed daemon session row: invalid {field}")]
  InvalidField { field: &'static str },
}

struct SessionListRow<'a> {
  id: &'a str,
  source: &'a Value,
  status: ListStatus,
  message_count: f64,
  attached_clients: f64,
}

impl<'a> SessionListRow<'a> {
  fn parse(value: &'a Value) -> Result<Self, SessionListError> {
    let required_text = |field: &'static str| {
      value
        .get(field)
        .and_then(Value::as_str)
        .ok_or(SessionListError::InvalidField { field })
    };
    let id = required_text("id")?;
    required_text("sessionId")?;
    required_text("cwd")?;
    let lifecycle = required_text("lifecycle")?;
    let activity = required_text("activity")?;
    for field in ["isSessionActive", "isStreaming", "isCompacting"] {
      if !value.get(field).is_some_and(Value::is_boolean) {
        return Err(SessionListError::InvalidField { field });
      }
    }
    let message_count = required_number(value, "messageCount")?;
    let attached_clients = required_number(value, "attachedClients")?;
    let actions = value
      .get("sessionActions")
      .filter(|actions| actions.get("queuedCount").and_then(Value::as_f64).is_some())
      .ok_or(SessionListError::InvalidField {
        field: "sessionActions.queuedCount",
      })?;
    if let Some(count) = value.get("unfinishedActionCount") {
      if count.as_f64().is_none() {
        return Err(SessionListError::InvalidField {
          field: "unfinishedActionCount",
        });
      }
    }
    for (key, field) in [
      ("steering", "sessionActions.steering"),
      ("followUps", "sessionActions.followUps"),
    ] {
      if !actions.get(key).is_some_and(Value::is_array) {
        return Err(SessionListError::InvalidField { field });
      }
    }
    Ok(Self {
      id,
      source: value,
      status: ListStatus::of(lifecycle, activity),
      message_count,
      attached_clients,
    })
  }
}

fn required_number(value: &Value, field: &'static str) -> Result<f64, SessionListError> {
  value
    .get(field)
    .and_then(Value::as_f64)
    .ok_or(SessionListError::InvalidField { field })
}

pub(crate) fn string_field<'a>(value: &'a Value, path: &str) -> Option<&'a str> {
  pointer(value, path).and_then(Value::as_str)
}

fn number_field(value: &Value, path: &str) -> Option<f64> {
  pointer(value, path).and_then(Value::as_f64)
}

fn pointer<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
  path
    .split('.')
    .try_fold(value, |current, key| current.get(key))
}

pub(crate) fn get_session_summaries(data: &Value) -> Option<&[Value]> {
  let sessions = data.get("sessions")?.as_array()?;
  sessions
    .iter()
    .all(|session| SessionListRow::parse(session).is_ok())
    .then_some(sessions)
}

pub(crate) fn live_session_summary(data: &Value) -> Option<&str> {
  string_field(data, "activeSessionId").filter(|_| SessionListRow::parse(data).is_ok())
}

fn model_fields(summary: &Value) -> Option<(&str, &str)> {
  let model = summary.get("model")?;
  model
    .get("provider")
    .and_then(Value::as_str)
    .zip(model.get("id").and_then(Value::as_str))
}

pub(crate) fn session_jsonl_row(summary: &Value) -> Value {
  let mut row = serde_json::Map::new();
  if let Some(id) = summary
    .get("sessionId")
    .and_then(Value::as_str)
    .or_else(|| string_field(summary, "id"))
  {
    row.insert("id".to_owned(), Value::from(id));
  }
  for (key, source) in [
    ("activeId", "activeSessionId"),
    ("name", "sessionName"),
    ("lifecycle", "lifecycle"),
    ("activity", "activity"),
    ("created", "created"),
    ("modified", "modified"),
    ("parentSessionPath", "parentSessionPath"),
    ("parentSessionId", "parentSessionId"),
  ] {
    if let Some(text) = string_field(summary, source) {
      row.insert(key.to_owned(), Value::from(text));
    }
  }
  if let Some((provider, id)) = model_fields(summary) {
    row.insert(
      "model".to_owned(),
      json!({ "provider": provider, "id": id }),
    );
  }
  if let Some(depth) = number_field(summary, "rlmDepth") {
    row.insert("rlmDepth".to_owned(), json!(depth as u64));
  }
  Value::Object(row)
}

const LIST_HEADERS: [&str; 7] = [
  "name", "id", "status", "age", "model", "messages", "clients",
];

pub(crate) fn format_session_list_table(sessions: &[Value]) -> Result<String, SessionListError> {
  let now = crate::util_time::now_ms();
  let mut sorted = sessions
    .iter()
    .map(SessionListRow::parse)
    .collect::<Result<Vec<_>, _>>()?;
  sorted.sort_by_key(|row| row.status);
  let rows: Vec<[String; 7]> = sorted
    .into_iter()
    .map(|row| {
      [
        crate::sanitize::line(
          row
            .source
            .get("sessionName")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        ),
        format_session_display_id(row.id),
        row.status.label().to_owned(),
        format_session_age(row.source.get("modified").and_then(Value::as_str), now),
        model_fields(row.source).map_or_default(|(provider, id)| format!("{provider}/{id}")),
        (row.message_count as u64).to_string(),
        (row.attached_clients as u64).to_string(),
      ]
    })
    .collect();
  Ok(crate::table::format_table(&LIST_HEADERS, &rows))
}

pub(crate) fn format_session_display_id(id: &str) -> String {
  normalize_hex_session_id(id).map_or_else(
    || tail(id, DISPLAY_ID_LENGTH),
    |normalized| tail(&normalized, DISPLAY_ID_LENGTH),
  )
}

pub(crate) fn matches_session_id_suffix(candidate: &str, suffix: &str) -> bool {
  normalize_hex_session_id(candidate)
    .zip(normalize_hex_session_id(suffix))
    .is_some_and(|(candidate, suffix)| candidate.ends_with(&suffix))
}

pub(crate) fn format_session_age(modified: Option<&str>, now_ms: u64) -> String {
  let Some(modified_ms) = modified.and_then(parse_iso_ms) else {
    return String::new();
  };
  crate::util_time::duration_unit(
    now_ms.saturating_sub(modified_ms) / 1000,
    &[(60, "m"), (60, "h"), (24, "d"), (7, "w"), (52, "y")],
  )
}

pub(crate) fn parse_iso_ms(text: &str) -> Option<u64> {
  let text = text.trim();
  let (date, rest) = text.split_once('T')?;
  let (time, offset_ms) = eukhe_types::calendar::split_offset_ms(rest)?;
  let offset_ms = offset_ms?;
  let days = eukhe_types::calendar::parse_date_days(date)?;
  let (hour, minute, second, millis) = parse_time_parts(time)?;
  let clock_ms = i64::from(hour) * 3_600_000
    + i64::from(minute) * 60_000
    + i64::from(second) * 1_000
    + i64::from(millis);
  let ms = days
    .checked_mul(86_400_000)?
    .checked_add(clock_ms)?
    .checked_sub(offset_ms)?;
  u64::try_from(ms).ok()
}

fn parse_time_parts(time: &str) -> Option<(u32, u32, u32, u32)> {
  let mut parts = time.split(':');
  let hour = parts.next()?.parse::<u32>().ok()?;
  let minute = parts.next()?.parse::<u32>().ok()?;
  let seconds_text = parts.next()?;
  if parts.next().is_some() {
    return None;
  }
  let (second, millis) = if let Some((second, fraction)) = seconds_text.split_once('.') {
    (
      second.parse().ok()?,
      eukhe_types::calendar::fraction_ms(fraction)?,
    )
  } else {
    (seconds_text.parse().ok()?, 0)
  };
  if hour > 23 || minute > 59 || second > 59 {
    return None;
  }
  Some((hour, minute, second, millis))
}

#[cfg(test)]
#[path = "daemon_session_list_tests.rs"]
mod tests;
