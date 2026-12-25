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

/// The saved-session shape of the same summary: the branch fields the
/// scan rows carry and a creation stamp.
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
  // The row is exactly these fields, nothing of the wire summary
  // the table reads.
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
  // The live summary carries no branch fields: they stay absent.
  let row = session_jsonl_row(&summary());
  assert!(row.get("rlmDepth").is_none());
  assert!(row.get("parentSessionPath").is_none());
  assert!(row.get("created").is_none());
  // A row without a session id keeps the roster id.
  let mut anonymous = summary();
  anonymous.as_object_mut().unwrap().remove("sessionId");
  let row = session_jsonl_row(&anonymous);
  assert_eq!(row["id"], "b72ad7009b11");
  // A model without both halves projects nothing.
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
  let now = 1_789_583_426_272u64; // 2026-09-16T18:30:26.272Z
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
