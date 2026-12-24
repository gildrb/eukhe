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

fn is_session_summary(value: &Value) -> bool {
  ["id", "sessionId", "cwd", "lifecycle", "activity"]
    .iter()
    .all(|key| value.get(key).is_some_and(Value::is_string))
    && ["isSessionActive", "isStreaming", "isCompacting"]
      .iter()
      .all(|key| value.get(key).is_some_and(Value::is_boolean))
    && [
      "attachedClients",
      "messageCount",
      "sessionActions.queuedCount",
    ]
    .iter()
    .all(|key| number_field(value, key).is_some())
    && value
      .get("unfinishedActionCount")
      .is_none_or(|count| count.as_f64().is_some())
    && ["sessionActions.steering", "sessionActions.followUps"]
      .iter()
      .all(|key| pointer(value, key).is_some_and(Value::is_array))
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
  sessions.iter().all(is_session_summary).then_some(sessions)
}

pub(crate) fn live_session_summary(data: &Value) -> Option<&str> {
  string_field(data, "activeSessionId").filter(|_| is_session_summary(data))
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

pub(crate) fn format_session_list_table(sessions: &[Value]) -> String {
  let now = crate::util_time::now_ms();
  let mut sorted: Vec<_> = sessions
    .iter()
    .map(|session| {
      let status = ListStatus::of(
        session["lifecycle"].as_str().expect("validated lifecycle"),
        session["activity"].as_str().expect("validated activity"),
      );
      (status, session)
    })
    .collect();
  sorted.sort_by_key(|(status, _)| *status);
  let rows: Vec<[String; 7]> = sorted
    .into_iter()
    .map(|(status, session)| {
      let count = |key| (number_field(session, key).expect("validated count") as u64).to_string();
      [
        crate::sanitize::line(string_field(session, "sessionName").unwrap_or_default()),
        format_session_display_id(session["id"].as_str().expect("validated id")),
        status.label().to_owned(),
        format_session_age(string_field(session, "modified"), now),
        model_fields(session).map_or_default(|(provider, id)| format!("{provider}/{id}")),
        count("messageCount"),
        count("attachedClients"),
      ]
    })
    .collect();
  crate::table::format_table(&LIST_HEADERS, &rows)
}

pub(crate) fn format_session_display_id(id: &str) -> String {
  let normalized = normalize_session_id(id);
  if is_hex(&normalized) {
    return tail(&normalized, DISPLAY_ID_LENGTH);
  }
  tail(id, DISPLAY_ID_LENGTH)
}

pub(crate) fn matches_session_id_suffix(candidate: &str, suffix: &str) -> bool {
  let normalized_candidate = normalize_session_id(candidate);
  let normalized_suffix = normalize_session_id(suffix);
  is_hex(&normalized_candidate)
    && is_hex(&normalized_suffix)
    && normalized_candidate.ends_with(&normalized_suffix)
}

fn normalize_session_id(id: &str) -> String {
  id.replace('-', "").to_lowercase()
}

fn is_hex(value: &str) -> bool {
  !value.is_empty() && value.chars().all(|c| c.is_ascii_hexdigit())
}

fn tail(value: &str, length: usize) -> String {
  if value.chars().count() > length {
    let skip = value.chars().count() - length;
    value.chars().skip(skip).collect()
  } else {
    value.to_string()
  }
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
  let (second, millis) = match seconds_text.split_once('.') {
    Some((second, fraction)) => (
      second.parse().ok()?,
      eukhe_types::calendar::fraction_ms(fraction)?,
    ),
    None => (seconds_text.parse().ok()?, 0),
  };
  if hour > 23 || minute > 59 || second > 59 {
    return None;
  }
  Some((hour, minute, second, millis))
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  fn summary() -> Value {
    json!({
        "id": "b72ad7009b11",
        "sessionId": "01a0ab7c-0239-74b8-97ba-5db0e6ff35ae",
        "activeSessionId": "b72ad7009b11",
        "sessionName": "research",
        "cwd": "/tmp/pa-golden/work",
        "lifecycle": "resident",
        "activity": "idle",
        "isSessionActive": false,
        "isStreaming": false,
        "isCompacting": false,
        "attachedClients": 0,
        "messageCount": 3,
        "unfinishedActionCount": 0,
        "modified": "2026-09-16T18:30:26.272Z",
        "model": { "id": "z-ai/glm-5.3", "provider": "local-inference" },
        "sessionActions": { "queuedCount": 0, "steering": [], "followUps": [] },
    })
  }

  fn saved_summary() -> Value {
    let mut saved = summary();
    saved["rlmDepth"] = json!(2);
    saved["parentSessionPath"] = json!("/tmp/pa-golden/parent.jsonl");
    saved["parentSessionId"] = json!("01a0ab7c-0239-74b8-97ba-000000000001");
    saved["created"] = json!("2026-09-16T18:00:00.000Z");
    saved
  }

  #[test]
  fn sessions_jsonl_row_carries_identity_status_model_timestamps_branch() {
    let row = session_jsonl_row(&saved_summary());
    assert_eq!(row["id"], "01a0ab7c-0239-74b8-97ba-5db0e6ff35ae");
    assert_eq!(row["activeId"], "b72ad7009b11");
    assert_eq!(row["name"], "research");
    assert_eq!(row["lifecycle"], "resident");
    assert_eq!(row["activity"], "idle");
    assert_eq!(row["model"]["provider"], "local-inference");
    assert_eq!(row["model"]["id"], "z-ai/glm-5.3");
    assert_eq!(row["created"], "2026-09-16T18:00:00.000Z");
    assert_eq!(row["modified"], "2026-09-16T18:30:26.272Z");
    assert_eq!(row["rlmDepth"], 2);
    assert_eq!(row["parentSessionPath"], "/tmp/pa-golden/parent.jsonl");
    assert_eq!(
      row["parentSessionId"],
      "01a0ab7c-0239-74b8-97ba-000000000001"
    );
    let mut keys: Vec<&str> = row
      .as_object()
      .unwrap()
      .keys()
      .map(String::as_str)
      .collect();
    keys.sort_unstable();
    assert_eq!(
      keys,
      [
        "activeId",
        "activity",
        "created",
        "id",
        "lifecycle",
        "model",
        "modified",
        "name",
        "parentSessionId",
        "parentSessionPath",
        "rlmDepth",
      ]
    );
  }

  #[test]
  fn sessions_jsonl_row_omits_absent_fields_and_falls_back_for_the_id() {
    let row = session_jsonl_row(&summary());
    assert!(row.get("rlmDepth").is_none());
    assert!(row.get("parentSessionPath").is_none());
    assert!(row.get("created").is_none());
    let mut anonymous = summary();
    anonymous.as_object_mut().unwrap().remove("sessionId");
    let row = session_jsonl_row(&anonymous);
    assert_eq!(row["id"], "b72ad7009b11");
    let mut half = summary();
    half["model"] = json!({ "provider": "local-inference" });
    assert!(session_jsonl_row(&half).get("model").is_none());
  }

  #[test]
  fn table_matches_captured_ts_golden_shape() {
    let data = json!({ "sessions": [summary()] });
    let sessions = get_session_summaries(&data).unwrap();
    let table = format_session_list_table(sessions);
    let lines: Vec<&str> = table.lines().collect();
    assert_eq!(
      lines[0],
      "name      id            status  age  model                         messages  clients"
    );
    assert!(
      lines[1].starts_with("research  b72ad7009b11  idle"),
      "{lines:?}"
    );
    assert!(
      lines[1].contains("local-inference/z-ai/glm-5.3"),
      "{lines:?}"
    );
  }

  #[test]
  fn archived_rows_sort_after_idle() {
    let mut archived = summary();
    archived["lifecycle"] = json!("archived");
    let mut working = summary();
    working["activity"] = json!("working");
    let data = json!({ "sessions": [archived, working, summary()] });
    let sessions = get_session_summaries(&data).unwrap();
    let table = format_session_list_table(sessions);
    let lines: Vec<&str> = table.lines().collect();
    assert!(lines[1].contains("working"), "{lines:?}");
    assert!(lines[2].contains("idle"), "{lines:?}");
    assert!(lines[3].contains("archived"), "{lines:?}");
  }

  #[test]
  fn malformed_rows_do_not_validate() {
    let mut broken = summary();
    broken["attachedClients"] = json!("many");
    assert!(get_session_summaries(&json!({ "sessions": [broken] })).is_none());
  }

  #[test]
  fn display_id_uses_last_hex_chars() {
    assert_eq!(
      format_session_display_id("01a0ab7c-0239-74b8-97ba-5db0e6ff35ae"),
      "5db0e6ff35ae"
    );
    assert_eq!(format_session_display_id("short"), "short");
    assert_eq!(format_session_display_id("n"), "n");
  }

  #[test]
  fn suffix_matching_normalizes_both_sides() {
    assert!(matches_session_id_suffix(
      "01a0ab7c-0239-74b8-97ba-5db0e6ff35ae",
      "5db0e6ff35ae"
    ));
    assert!(!matches_session_id_suffix("worker-abc", "abc"));
  }

  #[test]
  fn age_buckets_like_ts() {
    let now = 1_789_583_426_272u64;
    assert_eq!(
      format_session_age(Some("2026-09-16T18:30:26.272Z"), now),
      "0s"
    );
    assert_eq!(
      format_session_age(Some("2026-09-16T18:29:26.272Z"), now),
      "1m"
    );
    assert_eq!(
      format_session_age(Some("2026-09-16T17:30:26.272Z"), now),
      "1h"
    );
    assert_eq!(
      format_session_age(Some("2026-09-15T18:30:26.272Z"), now),
      "1d"
    );
    assert_eq!(
      format_session_age(Some("2026-09-09T18:30:26.272Z"), now),
      "1w"
    );
    assert_eq!(format_session_age(None, now), "");
  }

  #[test]
  fn iso_parse_round_trips_known_values() {
    assert_eq!(parse_iso_ms("1970-01-01T00:00:00.000Z"), Some(0));
    assert_eq!(
      parse_iso_ms("2026-09-16T18:30:26.272Z"),
      Some(1_789_583_426_272)
    );
    assert_eq!(
      parse_iso_ms("2026-09-16T18:30:26Z"),
      Some(1_789_583_426_000)
    );
    assert_eq!(
      parse_iso_ms("2026-09-16T18:30:26.272+02:00"),
      Some(1_789_583_426_272 - 7_200_000)
    );
    assert_eq!(
      parse_iso_ms("2026-09-16T18:30:26.272-00:30"),
      Some(1_789_583_426_272 + 1_800_000)
    );
    assert_eq!(parse_iso_ms("bogus"), None);
    assert_eq!(parse_iso_ms("1970-01-01T"), None);
    assert_eq!(parse_iso_ms("1970-01-01Tλ:00:00Z"), None);
    assert_eq!(
      parse_iso_ms("999999999999999999999999-01-01T00:00:00Z"),
      None
    );
    assert_eq!(
      parse_iso_ms("1970-01-01T00:00:00+999999999999999999:00"),
      None
    );
    assert_eq!(parse_iso_ms("1970-01-01T00:00:00"), None);
    assert_eq!(parse_iso_ms("2026-03-19T13:02:01.123:99Z"), None);
    assert_eq!(parse_iso_ms("1970-01-01Tλ:00:00"), None);
    assert_eq!(
      parse_iso_ms("1970-01-01T00:00:00.04-01:30"),
      Some(5_400_040)
    );
  }
}
