use super::*;

fn entry(json: &str) -> FileEntry {
  serde_json::from_str(json).expect("deserialize entry")
}

fn assert_roundtrips(json: &str) {
  let original: Value = serde_json::from_str(json).unwrap();
  let out = serde_json::to_string(&entry(json)).expect("serialize entry");
  let reparsed: Value = serde_json::from_str(&out).unwrap();
  assert_eq!(original, reparsed, "round trip changed the value: {out}");
}

#[test]
fn unknown_entry_type_is_preserved_verbatim() {
  // Live shape from a daemon semantic-edge stream: an entry kind this
  // version does not model must not fail the load.
  let json = r#"{"type":"request_started","request_id":"r","session_id":"s"}"#;
  let FileEntry::Unknown { rest } = entry(json) else {
    panic!("expected an Unknown entry");
  };
  assert_eq!(rest.get("request_id").and_then(Value::as_str), Some("r"));
  assert_roundtrips(json);
}

#[test]
fn unknown_entry_keeps_tree_fields() {
  let json =
    r#"{"type":"future_kind","id":"f1","parentId":"p1","timestamp":"2026-01-01T00:00:00.000Z"}"#;
  let parsed = entry(json);
  assert_eq!(parsed.id(), Some("f1"));
  assert_eq!(parsed.parent_id(), Some("p1"));
  assert_eq!(parsed.timestamp(), "2026-01-01T00:00:00.000Z");
  assert_roundtrips(json);
}

#[test]
fn malformed_known_entry_degrades_to_unknown_verbatim() {
  // A known tag with an invalid payload must not fail the whole session
  // load; the line is preserved exactly as written.
  let json = r#"{"type":"model_change","id":"m1","provider":123,"modelId":null}"#;
  let FileEntry::Unknown { rest } = entry(json) else {
    panic!("expected an Unknown entry");
  };
  assert_eq!(
    rest.get("type").and_then(Value::as_str),
    Some("model_change")
  );
  assert_roundtrips(json);
}

#[test]
fn non_object_entry_is_rejected() {
  assert!(serde_json::from_str::<FileEntry>(r#""not an entry""#).is_err());
}

#[test]
fn session_header_rejects_ids_that_are_not_a_file_name() {
  let ids = [
    "019a0000-0000-7000-8000-000000000000",
    "../../outside",
    "/abs/outside",
    "a\\b",
    "C:outside",
    "..",
    ".",
    "",
    "a\0b",
  ];
  let parsed: Vec<bool> = ids
    .iter()
    .map(|id| {
      let line = serde_json::json!({
          "type": "session", "version": 3, "id": id,
          "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/w"
      })
      .to_string();
      matches!(entry(&line), FileEntry::Header { .. })
    })
    .collect();
  assert_eq!(
    parsed,
    [true, false, false, false, false, false, false, false, false]
  );
}
